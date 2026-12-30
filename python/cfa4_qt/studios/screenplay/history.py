# SPDX-License-Identifier: GPL-3.0-or-later
"""Earlier saved states of a branch: look at one and bring it back (ST-AC-19).

Restoring saves the old document as a new revision, so nothing is lost."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from PySide6.QtCore import Qt
from PySide6.QtGui import QFontDatabase
from PySide6.QtWidgets import (
    QDialog,
    QDialogButtonBox,
    QHBoxLayout,
    QListWidget,
    QListWidgetItem,
    QPlainTextEdit,
    QPushButton,
    QVBoxLayout,
    QWidget,
)

from ...i18n import tr

Preview = Callable[[int, Callable[[dict[str, Any], str, str], None]], None]


class HistoryDialog(QDialog):
    def __init__(
        self,
        parent: QWidget,
        revisions: list[int],
        head: int,
        load: Preview,
        restore: Callable[[dict[str, Any], str], None],
    ) -> None:
        """``load(revision, done(doc, content hash, text))``; ``restore(doc, content hash)``."""
        super().__init__(parent)
        self.setObjectName("studio.screenplay.history")
        self.setWindowTitle(tr("Earlier states"))
        self.resize(720, 480)
        self._head = head
        self._load = load
        self._restore = restore
        self._chosen: tuple[dict[str, Any], str] | None = None

        self.list = QListWidget()
        self.list.setObjectName("studio.screenplay.history.list")
        for number in revisions:
            label = tr("Revision {number}").replace("{number}", str(number))
            if number == head:
                label += " – " + tr("current")
            item = QListWidgetItem(label)
            item.setData(Qt.ItemDataRole.UserRole, number)
            self.list.addItem(item)
        self.preview = QPlainTextEdit()
        self.preview.setObjectName("studio.screenplay.history.text")
        self.preview.setReadOnly(True)
        self.preview.setFont(QFontDatabase.systemFont(QFontDatabase.SystemFont.FixedFont))

        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Close)
        buttons.button(QDialogButtonBox.StandardButton.Close).setText(tr("Close"))
        buttons.rejected.connect(self.reject)
        self.restore_button = QPushButton(tr("Restore"))
        self.restore_button.setObjectName("studio.screenplay.history.restore")
        self.restore_button.setEnabled(False)
        self.restore_button.clicked.connect(lambda _checked=False: self._restore_chosen())
        buttons.addButton(self.restore_button, QDialogButtonBox.ButtonRole.ActionRole)

        views = QHBoxLayout()
        views.addWidget(self.list, 1)
        views.addWidget(self.preview, 3)
        layout = QVBoxLayout(self)
        layout.addLayout(views)
        layout.addWidget(buttons)
        self.list.currentItemChanged.connect(lambda item, _previous: self._show(item))

    def _show(self, item: QListWidgetItem | None) -> None:
        self._chosen = None
        self.restore_button.setEnabled(False)
        self.preview.clear()
        if item is None:
            return
        number = int(item.data(Qt.ItemDataRole.UserRole))

        def loaded(doc: dict[str, Any], content_hash: str, text: str) -> None:
            current = self.list.currentItem()
            if current is None or int(current.data(Qt.ItemDataRole.UserRole)) != number:
                return
            self._chosen = (doc, content_hash)
            self.preview.setPlainText(text)
            self.restore_button.setEnabled(number != self._head)

        self._load(number, loaded)

    def _restore_chosen(self) -> None:
        if self._chosen is not None:
            self._restore(*self._chosen)
            self.accept()
