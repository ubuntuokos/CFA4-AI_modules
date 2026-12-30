# SPDX-License-Identifier: GPL-3.0-or-later
"""Story development of the loaded screenplay: logline, synopsis, treatment and the outline of
acts, chapters, plot lines, conflicts, turning points and alternative endings
(CFA4-STORY-SCREENPLAY-001 4.2). Saved with the screenplay, as a new revision."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from PySide6.QtWidgets import (
    QComboBox,
    QFormLayout,
    QHBoxLayout,
    QLineEdit,
    QListWidget,
    QPlainTextEdit,
    QPushButton,
    QVBoxLayout,
    QWidget,
)

from ...i18n import tr

KINDS = (
    ("ACT", "Act"),
    ("CHAPTER", "Chapter"),
    ("PLOT_LINE", "Plot line"),
    ("CONFLICT", "Conflict"),
    ("TURNING_POINT", "Turning point"),
    ("ENDING", "Alternative ending"),
)
PROSE = (("logline", "Logline"), ("synopsis", "Synopsis"), ("treatment", "Treatment"))


class StoryTab(QWidget):
    def __init__(self, save: Callable[[dict[str, Any]], None], changed: Callable[[], None]) -> None:
        super().__init__()
        self._save = save
        self._changed = changed
        self._notes: list[dict[str, str]] = []
        self._saved: dict[str, Any] = {}
        self._filling = False
        self._allowed = False

        form = QFormLayout()
        self.prose: dict[str, QPlainTextEdit] = {}
        for key, label in PROSE:
            box = QPlainTextEdit()
            box.setObjectName(f"studio.screenplay.story.{key}")
            box.setTabChangesFocus(True)
            box.textChanged.connect(self._edited)
            self.prose[key] = box
            form.addRow(tr(label), box)

        self.list = QListWidget()
        self.list.setObjectName("studio.screenplay.story.outline")
        self.list.currentRowChanged.connect(self._chosen)
        self.kind = QComboBox()
        self.kind.setObjectName("studio.screenplay.story.kind")
        for value, label in KINDS:
            self.kind.addItem(tr(label), value)
        self.kind.activated.connect(lambda _index: self._note_edited())
        self.title = QLineEdit()
        self.title.setObjectName("studio.screenplay.story.title")
        self.title.setMaxLength(160)
        self.title.textEdited.connect(lambda _text: self._note_edited())
        self.text = QPlainTextEdit()
        self.text.setObjectName("studio.screenplay.story.text")
        self.text.setTabChangesFocus(True)
        self.text.textChanged.connect(self._note_edited)
        note = QFormLayout()
        note.addRow(tr("Kind"), self.kind)
        note.addRow(tr("Title"), self.title)
        note.addRow(tr("Text"), self.text)

        buttons = QHBoxLayout()
        self.add_button = self._button(buttons, "add", "Add", self.add)
        self.remove_button = self._button(buttons, "remove", "Remove", self.remove)
        self.up_button = self._button(buttons, "up", "Move up", lambda: self.move_note(-1))
        self.down_button = self._button(buttons, "down", "Move down", lambda: self.move_note(1))
        self.save_button = self._button(buttons, "save", "Save story", self.save)

        layout = QVBoxLayout(self)
        layout.addLayout(form, 2)
        layout.addWidget(self.list, 1)
        layout.addLayout(note, 1)
        layout.addLayout(buttons)
        self.set_development({})

    def _button(self, row: QHBoxLayout, name: str, label: str, slot: Callable[[], None]) -> QPushButton:
        button = QPushButton(tr(label))
        button.setObjectName(f"studio.screenplay.story.{name}")
        button.clicked.connect(lambda _checked=False: slot())
        row.addWidget(button)
        return button

    def development(self) -> dict[str, Any]:
        """What would be saved; empty fields are left out as the program leaves them out."""
        out: dict[str, Any] = {key: box.toPlainText() for key, box in self.prose.items()}
        out["notes"] = [dict(n) for n in self._notes]
        return {key: value for key, value in out.items() if value}

    @property
    def dirty(self) -> bool:
        return self.development() != self._saved

    def set_development(self, value: dict[str, Any]) -> None:
        self._filling = True
        for key, box in self.prose.items():
            box.setPlainText(str(value.get(key, "")))
        self._notes = [
            {"kind": str(n.get("kind", "ACT")), "title": str(n.get("title", "")), "text": str(n.get("text", ""))}
            for n in value.get("notes") or []
        ]
        self.list.clear()
        self.list.addItems([self._line(n) for n in self._notes])
        self.list.setCurrentRow(0 if self._notes else -1)
        self._filling = False
        self._chosen(self.list.currentRow())
        self._saved = self.development()
        self._update_buttons()

    def set_allowed(self, loaded: bool, saveable: bool) -> None:
        """``saveable``: false while the script text has unsaved changes."""
        self.setEnabled(loaded)
        self._allowed = saveable
        self._update_buttons()

    def _line(self, note: dict[str, str]) -> str:
        label = next((label for value, label in KINDS if value == note["kind"]), note["kind"])
        return f"{tr(label)}: {note['title']}"

    def _chosen(self, row: int) -> None:
        if self._filling:
            return
        note = self._notes[row] if 0 <= row < len(self._notes) else None
        self._filling = True
        self.kind.setCurrentIndex(self.kind.findData(note["kind"]) if note else 0)
        self.title.setText(note["title"] if note else "")
        self.text.setPlainText(note["text"] if note else "")
        for widget in (self.kind, self.title, self.text):
            widget.setEnabled(note is not None)
        self._filling = False
        self._update_buttons()

    def _note_edited(self) -> None:
        row = self.list.currentRow()
        if self._filling or not 0 <= row < len(self._notes):
            return
        note = {"kind": str(self.kind.currentData()), "title": self.title.text(), "text": self.text.toPlainText()}
        self._notes[row] = note
        self.list.item(row).setText(self._line(note))
        self._edited()

    def _edited(self) -> None:
        if not self._filling:
            self._update_buttons()
            self._changed()

    def add(self) -> None:
        note = {"kind": str(self.kind.currentData()), "title": tr("New note"), "text": ""}
        self._notes.append(note)
        self.list.addItem(self._line(note))
        self.list.setCurrentRow(len(self._notes) - 1)
        self._edited()

    def remove(self) -> None:
        row = self.list.currentRow()
        if not 0 <= row < len(self._notes):
            return
        del self._notes[row]
        self._filling = True
        self.list.takeItem(row)
        self._filling = False
        self._chosen(self.list.currentRow())
        self._edited()

    def move_note(self, by: int) -> None:
        row = self.list.currentRow()
        to = row + by
        if not (0 <= row < len(self._notes) and 0 <= to < len(self._notes)):
            return
        self._notes[row], self._notes[to] = self._notes[to], self._notes[row]
        for index in (row, to):
            self.list.item(index).setText(self._line(self._notes[index]))
        self.list.setCurrentRow(to)
        self._edited()

    def save(self) -> None:
        if self.dirty and self._allowed:
            self._save(self.development())

    def _update_buttons(self) -> None:
        row = self.list.currentRow()
        self.remove_button.setEnabled(row >= 0)
        self.up_button.setEnabled(row > 0)
        self.down_button.setEnabled(0 <= row < len(self._notes) - 1)
        self.save_button.setEnabled(self._allowed and self.dirty)
