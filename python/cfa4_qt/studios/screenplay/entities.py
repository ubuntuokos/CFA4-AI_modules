# SPDX-License-Identifier: GPL-3.0-or-later
"""Profiles of the characters, locations and props of one screenplay (plan 25 and 29.2).

Characters and locations come from the script (``cfa4-screenplay index``); the profile the user
writes is a ``story.entity`` with its own version history.
"""

from __future__ import annotations

import hashlib
import json
from collections.abc import Callable
from typing import Any

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QFormLayout,
    QFrame,
    QHBoxLayout,
    QInputDialog,
    QLabel,
    QListWidget,
    QListWidgetItem,
    QPlainTextEdit,
    QPushButton,
    QScrollArea,
    QVBoxLayout,
    QWidget,
)

from ...i18n import N_, tr

SCHEMA = "cfa4.story.entity/1"
MAX_ID = 80  # the store's limit
FIELDS = {  # plan 29.2: Character Studio and World & Location Studio
    "CHARACTER": (
        ("description", "Description"),
        ("appearance", "Appearance"),
        ("clothing", "Clothing"),
        ("inner_traits", N_("Inner traits")),
        ("motivation", N_("Motivation")),
        ("goals", N_("Goals")),
        ("conflicts", N_("Conflicts")),
        ("arc", N_("Character arc")),
        ("history", "History"),
        ("dialogue_style", N_("Dialogue style")),
    ),
    "LOCATION": (
        ("description", "Description"),
        ("history", N_("Historical background")),
        ("environment", N_("Environment")),
    ),
    "PROP": (("description", "Description"),),
}

Call = Callable[[str, dict[str, Any], Callable[[dict[str, Any]], None]], None]


def entity_id(kind: str, name: str) -> str:
    """One id per kind and name: ``C:ANNA``. A long name is cut and made unique by its hash."""
    full = f"{kind[0]}:{name}"
    if len(full) <= MAX_ID:
        return full
    return f"{full[: MAX_ID - 17]}~{hashlib.sha256(name.encode()).hexdigest()[:16]}"


def content_hash(doc: dict[str, Any]) -> str:
    canonical = json.dumps(doc, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(canonical.encode()).hexdigest()


class EntityTab(QWidget):
    """The list of one kind and the profile of the selected one."""

    def __init__(
        self,
        kind: str,
        call: Call,
        show: Callable[[str], None],
        may_discard: Callable[[], bool],
    ) -> None:
        super().__init__()
        self.kind = kind
        self._call = call
        self._show = show
        self._may_discard = may_discard
        self.story = ""
        self.current = ""  # entity id of the shown profile
        self.version = 0
        self._loaded: dict[str, str] = {}
        self._names: dict[str, str] = {}  # entity id -> name
        self._scenes: dict[str, list[str]] = {}  # entity id -> headings
        self._stored: set[str] = set()
        self._links: dict[str, list[str]] = {}  # entity id -> lines of the story graph
        prefix = f"studio.screenplay.{kind.lower()}"

        self.list = QListWidget()
        self.list.setObjectName(f"{prefix}.list")
        self.list.currentItemChanged.connect(self._chosen)
        self.add_button = QPushButton(tr("Add…"))
        self.add_button.setObjectName(f"{prefix}.add")
        self.add_button.clicked.connect(lambda _checked=False: self._ask_name())
        left = QVBoxLayout()
        left.addWidget(self.list, 1)
        left.addWidget(self.add_button)

        self.fields: dict[str, QPlainTextEdit] = {}
        form = QFormLayout()
        form.setRowWrapPolicy(QFormLayout.RowWrapPolicy.WrapAllRows)
        for key, label in FIELDS[kind]:
            edit = QPlainTextEdit()
            edit.setObjectName(f"{prefix}.{key}")
            edit.setTabChangesFocus(True)
            edit.textChanged.connect(self._update_buttons)
            self.fields[key] = edit
            form.addRow(tr(label), edit)
        holder = QWidget()
        holder.setLayout(form)
        scroll = QScrollArea()
        scroll.setWidgetResizable(True)
        scroll.setFrameShape(QFrame.Shape.NoFrame)
        scroll.setWidget(holder)
        self.scenes = QLabel()
        self.scenes.setObjectName(f"{prefix}.scenes")
        self.scenes.setWordWrap(True)
        self.links = QLabel()
        self.links.setObjectName(f"{prefix}.links")
        self.links.setWordWrap(True)
        self.save_button = QPushButton(tr("Save profile"))
        self.save_button.setObjectName(f"{prefix}.save")
        self.save_button.clicked.connect(lambda _checked=False: self.save())
        right = QVBoxLayout()
        right.addWidget(scroll, 1)
        right.addWidget(self.scenes)
        right.addWidget(self.links)
        right.addWidget(self.save_button)

        layout = QHBoxLayout(self)
        layout.addLayout(left, 1)
        layout.addLayout(right, 2)
        self.clear()

    def _values(self) -> dict[str, str]:
        return {key: edit.toPlainText() for key, edit in self.fields.items()}

    @property
    def dirty(self) -> bool:
        return bool(self.current) and self._values() != self._loaded

    def _update_buttons(self) -> None:
        self.save_button.setEnabled(self.dirty)
        self.add_button.setEnabled(bool(self.story))

    def clear(self) -> None:
        self.story = ""
        self._names, self._scenes, self._stored, self._links = {}, {}, set(), {}
        self.list.clear()
        self._fill("", 0, {})

    def _fill(self, ident: str, version: int, values: dict[str, Any]) -> None:
        self.current, self.version = "", version
        for key, edit in self.fields.items():
            edit.setPlainText(str(values.get(key, "")))
            edit.setEnabled(bool(ident))
        self._loaded = self._values()
        self.current = ident
        headings = self._scenes.get(ident, [])
        self.scenes.setText(tr("Scenes: {list}").replace("{list}", ", ".join(headings)) if headings else "")
        self.links.setText("\n".join(self._links.get(ident, [])))
        self._update_buttons()

    def set_links(self, links: dict[str, list[str]]) -> None:
        """``links``: name -> lines saying whom and where the script connects it with."""
        self._links = {entity_id(self.kind, name): lines for name, lines in links.items()}
        self.links.setText("\n".join(self._links.get(self.current, [])))

    def set_entries(self, story: str, found: list[tuple[str, list[str]]], stored: list[str]) -> None:
        """``found``: (name, scene headings) from the script; ``stored``: ids with a profile.
        The shown profile and its unsaved text stay."""
        self.story = story
        self._names = {entity_id(self.kind, name): name for name, _ in found}
        self._scenes = {entity_id(self.kind, name): headings for name, headings in found}
        self._stored = set(stored)
        for ident in stored:
            self._names.setdefault(ident, ident[2:])
        if self.current:  # keep what is being edited even if the script no longer names it
            self._names.setdefault(self.current, self.current[2:])
        self.list.blockSignals(True)
        self.list.clear()
        for ident, name in sorted(self._names.items(), key=lambda item: item[1]):
            item = QListWidgetItem(name)
            item.setData(Qt.ItemDataRole.UserRole, ident)
            self.list.addItem(item)
            if ident == self.current:
                self.list.setCurrentItem(item)
        self.list.blockSignals(False)
        self._update_buttons()

    def select(self, name: str) -> None:
        ident = entity_id(self.kind, name)
        for row in range(self.list.count()):
            item = self.list.item(row)
            if item.data(Qt.ItemDataRole.UserRole) == ident:
                self.list.setCurrentItem(item)

    def _chosen(self, item: QListWidgetItem | None, previous: QListWidgetItem | None) -> None:
        if item is None:
            return
        ident = str(item.data(Qt.ItemDataRole.UserRole))
        if ident == self.current:
            return
        if self.dirty and not self._may_discard():
            self.list.blockSignals(True)
            self.list.setCurrentRow(self.list.row(previous) if previous is not None else -1)
            self.list.blockSignals(False)
            return
        self._fill("", 0, {})
        if ident not in self._stored:
            self._fill(ident, 0, {})
            return

        def loaded(result: dict[str, Any]) -> None:
            current = self.list.currentItem()
            doc = result.get("doc")
            if current is not None and current.data(Qt.ItemDataRole.UserRole) == ident and isinstance(doc, dict):
                self._fill(ident, int(result.get("version", 0)), doc)

        self._call("story.entity.load", {"storyId": self.story, "entityId": ident}, loaded)

    def _ask_name(self) -> None:
        name, ok = QInputDialog.getText(self, tr("Add…"), tr("Name"))
        if ok and name.strip():
            self.add(name)

    def add(self, name: str) -> None:
        """A profile for something the script does not name (yet)."""
        name = " ".join(name.split()).upper()
        ident = entity_id(self.kind, name)
        if ident not in self._names:
            self._names[ident] = name
            item = QListWidgetItem(name)
            item.setData(Qt.ItemDataRole.UserRole, ident)
            self.list.addItem(item)
        self.select(name)

    def save(self) -> None:
        if not self.dirty:
            return
        ident, version, values = self.current, self.version, self._values()
        doc = {"schema": SCHEMA, "name": self._names.get(ident, ident[2:]), **values}

        def saved(result: dict[str, Any]) -> None:
            self._stored.add(ident)
            if self.current == ident:
                self.version = int(result.get("version", version + 1))
                self._loaded = values
                self._update_buttons()
            self._show(tr("Profile saved"))

        params = {
            "storyId": self.story,
            "entityId": ident,
            "kind": self.kind,
            "expectedVersion": version,
            "doc": doc,
            "contentHash": content_hash(doc),
        }
        self._call("story.entity.save", params, saved)
