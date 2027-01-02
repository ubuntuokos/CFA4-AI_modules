# SPDX-License-Identifier: GPL-3.0-or-later
"""The editor of a skill draft (CFA4-SKILLS-PLAN-001 18.3).

A draft is a private folder outside the registry that the engine's ``skill.draft`` made; the window reads and writes
only that folder. Everything in it is untrusted text: it is shown and edited as plain text, never rendered or run.
Nothing changes by itself: hidden characters are removed only when the user asks.
"""

from __future__ import annotations

import os
import shutil
import unicodedata
from pathlib import Path
from typing import Any

from PySide6.QtWidgets import (
    QDialog,
    QFormLayout,
    QHBoxLayout,
    QInputDialog,
    QLabel,
    QLineEdit,
    QListWidget,
    QMessageBox,
    QPlainTextEdit,
    QPushButton,
    QSplitter,
    QVBoxLayout,
    QWidget,
)

from ..i18n import tr

SKILL_FILE = "SKILL.md"
MAX_FILES = 200
MAX_TOTAL = 5 * 1024 * 1024
MAX_PARTS = 9  # eight folder levels and the file, as the importer allows
# the front matter keys the editor writes itself; every other block of the file is kept as it is
OWN_KEYS = ("name", "description", "allowed-tools")


def hidden(text: str) -> bool:
    """A control, direction or zero-width character other than tab, newline and carriage return."""
    return any(c not in "\t\n\r" and unicodedata.category(c) in ("Cc", "Cf", "Cs", "Zl", "Zp") for c in text)


def strip_hidden(text: str) -> str:
    return "".join(c for c in text if c in "\t\n\r" or unicodedata.category(c) not in ("Cc", "Cf", "Cs", "Zl", "Zp"))


def scalar(value: str) -> str:
    """A front matter value the skill parser reads back: plain, else single-quoted on one line."""
    one = " ".join(value.split())
    plain = one[:1].isalnum() and one.isascii() and all(c.isalnum() or c in "_.-" for c in one)
    return one if plain else "'" + one.replace("'", "''") + "'"


def split_tools(text: str) -> list[str]:
    """Comma separated tools; a comma inside parentheses belongs to the tool."""
    out: list[str] = []
    current, depth = "", 0
    for char in text:
        depth += {"(": 1, ")": -1}.get(char, 0)
        if char == "," and depth <= 0:
            out.append(current)
            current = ""
        else:
            current += char
    return [t.strip() for t in [*out, current] if t.strip()]


def compose(original: str, body_start: int, name: str, description: str, tools: list[str], body: str) -> str:
    """``SKILL.md`` with the edited name, description, tools and body; other front matter blocks are kept."""
    head = original.split("\n")[1 : max(0, body_start - 1)] if body_start > 1 else []
    kept: list[str] = []
    skipping = False
    for line in head:
        if line[:1] not in (" ", "\t", "-", ""):
            skipping = line.split(":", 1)[0].strip() in OWN_KEYS
        if not skipping:
            kept.append(line)
    lines = ["---", f"name: {scalar(name)}", f"description: {scalar(description)}", *kept]
    if tools:
        lines.append("allowed-tools:")
        lines += [f"  - {scalar(t)}" for t in tools]
    return "\n".join([*lines, "---", "", body.strip("\n"), ""])


def safe_relative(path: str) -> bool:
    parts = path.split("/")
    return (
        0 < len(parts) <= MAX_PARTS
        and "\\" not in path
        and not hidden(path)
        and "\n" not in path
        and "\t" not in path
        and all(p not in ("", ".", "..", ".git") and len(p.encode("utf-8", "replace")) <= 255 for p in parts)
    )


def list_files(root: Path) -> list[str]:
    """The regular files of the draft (links are never followed), sorted, ``SKILL.md`` left out."""
    found: list[str] = []
    for folder, dirs, files in os.walk(root, followlinks=False):
        dirs[:] = [d for d in dirs if not os.path.islink(os.path.join(folder, d))]
        for name in files:
            path = Path(folder, name)
            if not path.is_symlink() and path != root / SKILL_FILE:
                found.append(path.relative_to(root).as_posix())
        if len(found) > MAX_FILES:
            break
    return sorted(found)[:MAX_FILES]


def read_text(path: Path) -> str | None:
    """The file as text, or None when it is not UTF-8 text the editor can keep unchanged."""
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    with os.fdopen(fd, "rb") as handle:
        data = handle.read(MAX_TOTAL + 1)
    if len(data) > MAX_TOTAL or b"\0" in data:
        return None
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return None


def write_text(root: Path, relative: str, text: str) -> None:
    """Write one file inside the draft, as a private plain file; a link in the way is refused."""
    if not safe_relative(relative):
        raise OSError(f"unsafe file name: {relative!r}")
    folder = root
    for part in relative.split("/")[:-1]:
        folder = folder / part
        if folder.is_symlink():
            raise OSError(f"a link is in the way: {folder}")
        folder.mkdir(mode=0o700, exist_ok=True)
    fd = os.open(root / relative, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o600)
    with os.fdopen(fd, "wb") as handle:
        handle.write(text.encode("utf-8", "replace"))


class DraftDialog(QDialog):
    """Edit one draft. ``save`` is True when the user asked to import it, ``discarded`` when they threw it away.
    Closing keeps the draft with what was typed."""

    def __init__(self, info: dict[str, Any], parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setObjectName("dialog.skillDraft")
        self.setWindowTitle(tr("Skill draft"))
        self.resize(900, 700)
        self.root = Path(str(info.get("path") or ""))
        self.save = False
        self.discarded = False
        self._original = read_text(self.root / SKILL_FILE) or ""
        self._body_start = int(info.get("body_start") or 0)
        self._current = ""  # the file shown in the file editor
        self._loaded: str | None = None  # its text as loaded

        box = QVBoxLayout(self)
        notice = self._notice(info)
        if notice:
            label = QLabel(notice)
            label.setObjectName("skillDraft.sources")
            label.setTextFormat(label.textFormat().PlainText)
            label.setWordWrap(True)
            box.addWidget(label)
        form = QFormLayout()
        self.name = self._line("skillDraft.name", str(info.get("name") or ""), 64)
        self.description = self._line("skillDraft.description", str(info.get("description") or ""), 1024)
        tools = info.get("allowed_tools")
        self.tools = self._line("skillDraft.tools", ", ".join(str(t) for t in tools) if isinstance(tools, list) else "", 4000)
        form.addRow(tr("Name"), self.name)
        form.addRow(tr("Description"), self.description)
        form.addRow(tr("Allowed tools (comma separated)"), self.tools)
        box.addLayout(form)

        split = QSplitter()
        self.body = QPlainTextEdit()
        self.body.setObjectName("skillDraft.body")
        self.body.setPlainText("\n".join(self._original.split("\n")[self._body_start :]).strip("\n"))
        split.addWidget(self.body)
        side = QWidget()
        column = QVBoxLayout(side)
        column.setContentsMargins(0, 0, 0, 0)
        self.files = QListWidget()
        self.files.setObjectName("skillDraft.files")
        column.addWidget(self.files)
        buttons = QHBoxLayout()
        self._button(buttons, tr("Add file…"), "skillDraft.addFile", self._add_file)
        self.remove_button = self._button(buttons, tr("Remove file"), "skillDraft.removeFile", self._remove_file)
        column.addLayout(buttons)
        self.file_view = QPlainTextEdit()
        self.file_view.setObjectName("skillDraft.file")
        column.addWidget(self.file_view, 1)
        split.addWidget(side)
        split.setSizes([540, 360])
        box.addWidget(split, 1)

        warn = QHBoxLayout()
        self.warning = QLabel(tr("There are hidden or direction-changing characters in the text."))
        self.warning.setObjectName("skillDraft.warning")
        warn.addWidget(self.warning, 1)
        self.clean_button = self._button(warn, tr("Remove them"), "skillDraft.clean", self._clean)
        box.addLayout(warn)
        self.status = QLabel()
        self.status.setObjectName("skillDraft.status")
        self.status.setTextFormat(self.status.textFormat().PlainText)
        self.status.setWordWrap(True)
        box.addWidget(self.status)
        actions = QHBoxLayout()
        self._button(actions, tr("Discard draft"), "skillDraft.discard", self._discard)
        actions.addStretch(1)
        self._button(actions, tr("Save as skill"), "skillDraft.save", self._save)
        self._button(actions, tr("Close (keep draft)"), "skillDraft.close", self.reject)
        box.addLayout(actions)

        self.files.currentTextChanged.connect(self._show_file)
        for edit in (self.name, self.description, self.tools):
            edit.textChanged.connect(lambda _t: self._check_hidden())
        self.body.textChanged.connect(self._check_hidden)
        self.file_view.textChanged.connect(self._check_hidden)
        self._head_shown = self._head()
        self._fill_files("")
        self._check_hidden()

    # ----- widgets -----
    def _line(self, name: str, text: str, limit: int) -> QLineEdit:
        edit = QLineEdit()
        edit.setObjectName(name)
        edit.setMaxLength(limit)
        edit.setText(text)
        return edit

    def _button(self, row: QHBoxLayout, text: str, name: str, action: Any) -> QPushButton:
        button = QPushButton(text)
        button.setObjectName(name)
        button.setAutoDefault(False)
        button.clicked.connect(lambda _c=False: action())
        row.addWidget(button)
        return button

    def _notice(self, info: dict[str, Any]) -> str:
        lines: list[str] = []
        sources = info.get("sources")
        for source in sources if isinstance(sources, list) else []:
            if not isinstance(source, dict):
                continue
            name, state = strip_hidden(str(source.get("name") or "?"))[:80], str(source.get("state") or "")[:20]
            licence = strip_hidden(str(source.get("license") or "-"))[:80]
            lines.append(f"{tr('Source')}: {name} ({tr('State')}: {state}, {tr('Licence')}: {licence})")
            if state in ("quarantined", "blocked"):
                lines.append(tr("This source is quarantined or blocked. The draft is checked again from the start."))
        return "\n".join(lines[:40])

    # ----- files -----
    def _fill_files(self, select: str) -> None:
        self.files.blockSignals(True)
        self.files.clear()
        names = list_files(self.root)
        self.files.addItems(names)
        self.files.blockSignals(False)
        if names:
            self.files.setCurrentRow(names.index(select) if select in names else 0)
        self._show_file(self.files.currentItem().text() if self.files.currentItem() else "")

    def _show_file(self, name: str) -> None:
        if not self._store_file():
            return
        self._current, self._loaded = name, None
        text = None
        if name:
            try:
                text = read_text(self.root / name)
            except OSError as exc:
                self.status.setText(str(exc))
        self.file_view.setPlainText("" if text is None else text)
        self._loaded = None if text is None else self.file_view.toPlainText()
        self.file_view.setReadOnly(text is None)
        self.file_view.setPlaceholderText(tr("(not a text file)") if name and text is None else "")
        self.remove_button.setEnabled(bool(name))
        self._check_hidden()

    def _store_file(self) -> bool:
        """Write the shown file only if it was edited, so untouched files stay byte for byte."""
        if not self._current or self._loaded is None or self.file_view.toPlainText() == self._loaded:
            return True
        try:
            write_text(self.root, self._current, self.file_view.toPlainText())
        except OSError as exc:
            self.status.setText(str(exc))
            return False
        self._loaded = self.file_view.toPlainText()
        return True

    def _add_file(self) -> None:
        name, ok = QInputDialog.getText(self, tr("Skill draft"), tr("File name inside the skill, for example references/notes.md:"))
        if ok:
            self.add_file(name.strip())

    def add_file(self, name: str) -> None:
        if not name:
            return
        if not safe_relative(name) or name == SKILL_FILE or (self.root / name).exists() or len(list_files(self.root)) >= MAX_FILES - 1:
            self.status.setText(tr("This file name cannot be used."))
            return
        if not self._store_file():
            return
        try:
            write_text(self.root, name, "")
        except OSError as exc:
            self.status.setText(str(exc))
            return
        self._current, self._loaded = "", None
        self._fill_files(name)

    def _remove_file(self) -> None:
        name = self._current
        if not name or QMessageBox.question(self, tr("Skill draft"), tr("Remove this file from the draft?")) != QMessageBox.StandardButton.Yes:
            return
        self._current, self._loaded = "", None
        try:
            (self.root / name).unlink()
            folder = (self.root / name).parent
            while folder != self.root and not any(folder.iterdir()):
                folder.rmdir()
                folder = folder.parent
        except OSError as exc:
            self.status.setText(str(exc))
        self._fill_files("")

    # ----- text -----
    def _head(self) -> tuple[str, str, str, str]:
        return self.name.text(), self.description.text(), self.tools.text(), self.body.toPlainText()

    def _check_hidden(self) -> None:
        found = any(hidden(t) for t in (*self._head(), self.file_view.toPlainText()))
        self.warning.setVisible(found)
        self.clean_button.setVisible(found)

    def _clean(self) -> None:
        for edit in (self.name, self.description, self.tools):
            edit.setText(strip_hidden(edit.text()))
        for view in (self.body, self.file_view):
            if not view.isReadOnly() and hidden(view.toPlainText()):
                view.setPlainText(strip_hidden(view.toPlainText()))

    # ----- result -----
    def store(self) -> bool:
        """Write what was typed into the draft. False (and the reason shown) when it could not be written."""
        if not self._store_file():
            return False
        if self._head() == self._head_shown:
            return True
        name, description, tools, body = self._head()
        text = compose(self._original, self._body_start, name, description, split_tools(tools), body)
        try:
            write_text(self.root, SKILL_FILE, text)
        except OSError as exc:
            self.status.setText(str(exc))
            return False
        self._head_shown = self._head()
        return True

    def _save(self) -> None:
        if not self.name.text().strip() or not self.description.text().strip():
            self.status.setText(tr("Give a name and a description."))
            return
        if self.store():
            self.save = True
            self.accept()

    def _discard(self) -> None:
        if QMessageBox.question(self, tr("Skill draft"), tr("Discard this draft? This cannot be undone.")) != QMessageBox.StandardButton.Yes:
            return
        folder = self.root.parent
        # only a draft folder the engine made: <...>/skill-drafts/<id>/skill
        if self.root.name == "skill" and folder.parent.name == "skill-drafts" and not folder.is_symlink():
            shutil.rmtree(folder, ignore_errors=True)
        self.discarded = True
        self.reject()

    def reject(self) -> None:
        if self.discarded or self.store():
            super().reject()
