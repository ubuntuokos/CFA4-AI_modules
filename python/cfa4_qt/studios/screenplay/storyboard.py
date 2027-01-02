# SPDX-License-Identifier: GPL-3.0-or-later
"""The shots of one scene and their frames (plan 29.3, SB-AC-02…05). The dialog edits a copy of
the scene's shot list; ``cfa4-screenplay shots`` checks it and saves it as a new revision.
Camera marking belongs to CAM-MARK and is not done here."""

from __future__ import annotations

import copy
from collections.abc import Callable
from typing import Any

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QComboBox,
    QDialog,
    QDialogButtonBox,
    QDoubleSpinBox,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QListWidget,
    QListWidgetItem,
    QPlainTextEdit,
    QPushButton,
    QSpinBox,
    QVBoxLayout,
    QWidget,
)

from ...i18n import N_, tr
from .entities import entity_id

TICKS_PER_MS = 254_016_000  # cfa4_time::Tick: 254 016 000 000 per second
PREFIX = "studio.screenplay.storyboard"
FRAMINGS = (
    ("", "—"),
    ("EXTREME_CLOSE_UP", N_("Extreme close-up")),
    ("CLOSE_UP", N_("Close-up")),
    ("MEDIUM_CLOSE_UP", N_("Medium close-up")),
    ("MEDIUM", N_("Medium shot")),
    ("MEDIUM_LONG", N_("Medium long shot")),
    ("LONG", N_("Long shot")),
    ("EXTREME_LONG", N_("Extreme long shot")),
)
MOVEMENTS = (
    ("STATIC", N_("Static")),
    ("PAN", "Pan"),
    ("TILT", "Tilt"),
    ("DOLLY_IN", N_("Dolly in")),
    ("DOLLY_OUT", N_("Dolly out")),
    ("TRUCK", N_("Truck")),
    ("CRANE", N_("Crane")),
    ("HANDHELD", N_("Handheld")),
    ("ZOOM", "Zoom"),
)


def milliseconds(ticks: int) -> int:
    return (ticks + TICKS_PER_MS // 2) // TICKS_PER_MS


def _code_box(name: str, choices: tuple[tuple[str, str], ...]) -> QComboBox:
    box = QComboBox()
    box.setObjectName(f"{PREFIX}.{name}")
    for code, label in choices:
        box.addItem(tr(label) if code else label, code)
    return box


class Rows(QWidget):
    """A list of dicts with add, remove and reorder; the owner shows the selected one."""

    def __init__(self, name: str, add: str, title: Callable[[int, dict[str, Any]], str], store: Callable[[], None], show: Callable[[], None]) -> None:
        super().__init__()
        self.rows: list[dict[str, Any]] = []
        self.current = -1
        self._title = title
        self._store = store
        self._show = show
        self.list = QListWidget()
        self.list.setObjectName(f"{PREFIX}.{name}.list")
        self.list.currentRowChanged.connect(self._chosen)
        buttons = QHBoxLayout()
        self.add_button = self._button(buttons, f"{name}.add", add, self.add)
        self.remove_button = self._button(buttons, f"{name}.remove", "Remove", self.remove)
        self.up_button = self._button(buttons, f"{name}.up", "Move up", lambda: self.move_by(-1))
        self.down_button = self._button(buttons, f"{name}.down", "Move down", lambda: self.move_by(1))
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.addWidget(self.list, 1)
        layout.addLayout(buttons)

    def _button(self, row: QHBoxLayout, name: str, label: str, slot: Callable[[], None]) -> QPushButton:
        button = QPushButton(tr(label))
        button.setObjectName(f"{PREFIX}.{name}")
        button.setAutoDefault(False)
        button.clicked.connect(lambda _checked=False: slot())
        row.addWidget(button)
        return button

    def set_rows(self, rows: list[dict[str, Any]]) -> None:
        self.rows = rows
        self._fill(0 if rows else -1)

    def _fill(self, current: int) -> None:
        self.list.blockSignals(True)
        self.list.clear()
        self.list.addItems([self._title(i, row) for i, row in enumerate(self.rows)])
        self.list.setCurrentRow(current)
        self.list.blockSignals(False)
        self.current = current
        self._buttons()
        self._show()

    def _chosen(self, row: int) -> None:
        self.keep()
        self.current = row
        self._buttons()
        self._show()

    def keep(self) -> None:
        """Put what the form holds into the selected row."""
        if 0 <= self.current < len(self.rows):
            self._store()
            self.list.item(self.current).setText(self._title(self.current, self.rows[self.current]))

    def _buttons(self) -> None:
        self.remove_button.setEnabled(self.current >= 0)
        self.up_button.setEnabled(self.current > 0)
        self.down_button.setEnabled(0 <= self.current < len(self.rows) - 1)

    def add(self) -> None:
        self.keep()
        self.rows.append({"id": ""})  # the program assigns the id
        self._fill(len(self.rows) - 1)

    def remove(self) -> None:
        if self.current >= 0:
            del self.rows[self.current]
            self._fill(min(self.current, len(self.rows) - 1))

    def move_by(self, by: int) -> None:
        to = self.current + by
        if self.current >= 0 and 0 <= to < len(self.rows):
            self.keep()
            self.rows.insert(to, self.rows.pop(self.current))
            self._fill(to)


class StoryboardDialog(QDialog):
    def __init__(self, parent: QWidget | None, scene: dict[str, Any], row: dict[str, Any]) -> None:
        """``scene`` is the stored scene, ``row`` its line of ``cfa4-screenplay index``."""
        super().__init__(parent)
        self.setObjectName(f"{PREFIX}.dialog")
        self.setWindowTitle(tr("Storyboard"))
        self.resize(900, 600)
        self._characters = {entity_id("CHARACTER", str(n)): str(n) for n in row.get("characters") or []}
        location = str(row.get("location", ""))
        self._locations = {entity_id("LOCATION", location): location} if location else {}

        self.shots = Rows("shot", "Add shot", self._shot_title, self._store_shot, self._show_shot)
        self.frames = Rows("frame", "Add frame", self._frame_title, self._store_frame, self._show_frame)

        self.name = self._line("name")
        self.framing = _code_box("framing", FRAMINGS)
        self.movement = _code_box("movement", MOVEMENTS)
        self.lens = QSpinBox()
        self.lens.setObjectName(f"{PREFIX}.lens")
        self.lens.setRange(0, 2000)
        self.lens.setSuffix(" mm")
        self.lens.setSpecialValueText("—")
        self.duration = QDoubleSpinBox()
        self.duration.setObjectName(f"{PREFIX}.duration")
        self.duration.setRange(0, 36_000)
        self.duration.setDecimals(3)
        self.duration.setSuffix(" s")
        self.duration.setSpecialValueText("—")
        self.notes = QPlainTextEdit()
        self.notes.setObjectName(f"{PREFIX}.notes")
        self.notes.setTabChangesFocus(True)
        self.characters = QListWidget()
        self.characters.setObjectName(f"{PREFIX}.characters")
        self.location = QComboBox()
        self.location.setObjectName(f"{PREFIX}.location")
        self.description = self._line("frame.description")
        self.image = self._line("frame.image")

        self.form = QWidget()
        form = QFormLayout(self.form)
        form.setContentsMargins(0, 0, 0, 0)
        form.addRow(tr("Name"), self.name)
        form.addRow(tr("Framing"), self.framing)
        form.addRow(tr("Lens"), self.lens)
        form.addRow(tr("Movement"), self.movement)
        form.addRow(tr("Duration"), self.duration)
        form.addRow(tr("Characters"), self.characters)
        form.addRow(tr("Location"), self.location)
        form.addRow(tr("Notes"), self.notes)
        form.addRow(tr("Frames"), self.frames)
        form.addRow(tr("Description"), self.description)
        form.addRow(tr("Picture"), self.image)

        columns = QHBoxLayout()
        columns.addWidget(self.shots, 1)
        columns.addWidget(self.form, 2)
        title = QLabel(str(scene.get("heading", "")))
        title.setTextFormat(Qt.TextFormat.PlainText)
        title.setWordWrap(True)
        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        layout = QVBoxLayout(self)
        layout.addWidget(title)
        layout.addLayout(columns, 1)
        layout.addWidget(buttons)
        self.shots.set_rows(copy.deepcopy(scene.get("shots") or []))

    def _line(self, name: str) -> QLineEdit:
        line = QLineEdit()
        line.setObjectName(f"{PREFIX}.{name}")
        return line

    def result_shots(self) -> list[dict[str, Any]]:
        self.frames.keep()
        self.shots.keep()
        return self.shots.rows

    # ----- shots -----
    def _shot_title(self, index: int, shot: dict[str, Any]) -> str:
        return f"{index + 1}. {shot.get('name') or ''}".rstrip()

    def _show_shot(self) -> None:
        index = self.shots.current
        shot = self.shots.rows[index] if index >= 0 else {}
        self.form.setEnabled(index >= 0)
        self.name.setText(str(shot.get("name", "")))
        self.framing.setCurrentIndex(max(0, self.framing.findData(shot.get("framing") or "")))
        self.movement.setCurrentIndex(max(0, self.movement.findData(shot.get("movement") or "STATIC")))
        self.lens.setValue(int(shot.get("lens_mm") or 0))
        self.duration.setValue(milliseconds(int(shot.get("duration") or 0)) / 1000)
        self.notes.setPlainText(str(shot.get("notes", "")))
        chosen = list(shot.get("characters") or [])
        self.characters.clear()
        # a reference to somebody who no longer speaks in the scene stays until unchecked
        for key in [*self._characters, *(c for c in chosen if c not in self._characters)]:
            item = QListWidgetItem(self._characters.get(key, key))
            item.setData(Qt.ItemDataRole.UserRole, key)
            item.setCheckState(Qt.CheckState.Checked if key in chosen else Qt.CheckState.Unchecked)
            self.characters.addItem(item)
        location = str(shot.get("location", ""))
        self.location.clear()
        self.location.addItem("—", "")
        for key, name in self._locations.items():
            self.location.addItem(name, key)
        if location and location not in self._locations:
            self.location.addItem(location, location)
        self.location.setCurrentIndex(max(0, self.location.findData(location)))
        self.frames.set_rows(shot.setdefault("frames", []) if index >= 0 else [])

    def _store_shot(self) -> None:
        self.frames.keep()
        shot = self.shots.rows[self.shots.current]
        shot["name"] = self.name.text().strip()
        shot["framing"] = self.framing.currentData() or None
        shot["movement"] = self.movement.currentData()
        shot["lens_mm"] = self.lens.value() or None
        shown = round(self.duration.value() * 1000)
        if shown != milliseconds(int(shot.get("duration") or 0)):  # else keep the exact ticks
            shot["duration"] = shown * TICKS_PER_MS
        shot["notes"] = self.notes.toPlainText().strip()
        items = (self.characters.item(i) for i in range(self.characters.count()))
        shot["characters"] = [i.data(Qt.ItemDataRole.UserRole) for i in items if i.checkState() == Qt.CheckState.Checked]
        shot["location"] = self.location.currentData() or ""

    # ----- frames -----
    def _frame_title(self, index: int, frame: dict[str, Any]) -> str:
        return f"{index + 1}. {frame.get('description') or ''}".rstrip()

    def _show_frame(self) -> None:
        index = self.frames.current
        frame = self.frames.rows[index] if index >= 0 else {}
        for line, key in ((self.description, "description"), (self.image, "image")):
            line.setEnabled(index >= 0)
            line.setText(str(frame.get(key, "")))

    def _store_frame(self) -> None:
        frame = self.frames.rows[self.frames.current]
        frame["description"] = self.description.text().strip()
        frame["image"] = self.image.text().strip()
