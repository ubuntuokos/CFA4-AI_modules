# SPDX-License-Identifier: GPL-3.0-or-later
"""The scenes of the loaded screenplay in order: where and when they play, who speaks in them,
and moving one earlier or later (plan 29.2 Scene)."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QAbstractItemView,
    QHBoxLayout,
    QHeaderView,
    QPushButton,
    QTableWidget,
    QTableWidgetItem,
    QVBoxLayout,
    QWidget,
)

from ...i18n import tr

COLUMNS = ("Heading", "Location", "Time of day", "Characters")


class SceneTab(QWidget):
    def __init__(self, move: Callable[[str, int], None], show: Callable[[str, int], None], number: Callable[[], None], card: Callable[[dict[str, Any]], None], board: Callable[[dict[str, Any]], None]) -> None:
        """``move(scene id, by)``; ``show(heading, n)`` jumps to the n-th scene with that heading."""
        super().__init__()
        self._move = move
        self._show = show
        self._card = card
        self._board = board
        self._rows: list[dict[str, Any]] = []
        self._movable = False

        self.table = QTableWidget(0, len(COLUMNS))
        self.table.setObjectName("studio.screenplay.scene.list")
        self.table.setHorizontalHeaderLabels([tr(c) for c in COLUMNS])
        self.table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
        self.table.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
        self.table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
        self.table.horizontalHeader().setSectionResizeMode(0, QHeaderView.ResizeMode.Stretch)
        self.table.itemSelectionChanged.connect(self._update_buttons)
        self.table.cellDoubleClicked.connect(lambda _row, _column: self.open_current())

        row = QHBoxLayout()
        self.up_button = self._button(row, "studio.screenplay.scene.up", "Move up", lambda: self.move_selected(-1))
        self.down_button = self._button(row, "studio.screenplay.scene.down", "Move down", lambda: self.move_selected(1))
        self.open_button = self._button(row, "studio.screenplay.scene.open", "Show in text", self.open_current)
        self.number_button = self._button(row, "studio.screenplay.scene.number", "Number scenes", number)
        self.card_button = self._button(row, "studio.screenplay.scene.card", "Scene card…", self.edit_card)
        self.board_button = self._button(row, "studio.screenplay.scene.storyboard", "Storyboard…", self.edit_storyboard)
        layout = QVBoxLayout(self)
        layout.addWidget(self.table, 1)
        layout.addLayout(row)
        self._update_buttons()

    def _button(self, row: QHBoxLayout, name: str, label: str, slot: Callable[[], None]) -> QPushButton:
        button = QPushButton(tr(label))
        button.setObjectName(name)
        button.clicked.connect(lambda _checked=False: slot())
        row.addWidget(button)
        return button

    def current(self) -> int:
        rows = self.table.selectionModel().selectedRows()
        return rows[0].row() if rows else -1

    def set_movable(self, movable: bool) -> None:
        """Moving saves a new revision, so it waits until the text has no unsaved change."""
        self._movable = movable
        self._update_buttons()

    def _update_buttons(self) -> None:
        row = self.current()
        self.up_button.setEnabled(self._movable and row > 0)
        self.down_button.setEnabled(self._movable and 0 <= row < len(self._rows) - 1)
        self.open_button.setEnabled(row >= 0)
        self.number_button.setEnabled(self._movable and bool(self._rows))
        self.card_button.setEnabled(self._movable and row >= 0)
        self.board_button.setEnabled(self._movable and row >= 0)

    def set_scenes(self, rows: list[dict[str, Any]]) -> None:
        kept = self._rows[self.current()]["id"] if self.current() >= 0 else None
        self._rows = rows
        self.table.clearSelection()
        self.table.setRowCount(len(rows))
        for index, scene in enumerate(rows):
            values = (scene["heading"], scene["location"], scene["time"], ", ".join(scene["characters"]))
            for column, value in enumerate(values):
                item = QTableWidgetItem(str(value))
                tip = str(value) if column else "\n".join([str(value), *(v for v in scene.get("card", {}).values() if v)])
                item.setData(Qt.ItemDataRole.ToolTipRole, tip)
                self.table.setItem(index, column, item)
            if scene["id"] == kept:
                self.table.selectRow(index)
        self._update_buttons()

    def edit_card(self) -> None:
        row = self.current()
        if row >= 0:
            self._card(self._rows[row])

    def edit_storyboard(self) -> None:
        row = self.current()
        if row >= 0:
            self._board(self._rows[row])

    def move_selected(self, by: int) -> None:
        row = self.current()
        if row >= 0:
            self._move(str(self._rows[row]["id"]), by)

    def open_current(self) -> None:
        row = self.current()
        if row >= 0:
            heading = str(self._rows[row]["heading"])
            self._show(heading, sum(1 for s in self._rows[:row] if s["heading"] == heading))
