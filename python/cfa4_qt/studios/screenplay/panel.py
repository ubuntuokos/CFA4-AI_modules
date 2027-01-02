# SPDX-License-Identifier: GPL-3.0-or-later
"""The Screenplay panel. The text is edited as Fountain; the stored document is CFA4 JSON
(``story.*`` engine methods, which keep every revision), and ``cfa4-screenplay`` converts.

Screenplays made here belong to no creative project yet (``projectId`` is not sent).
"""

from __future__ import annotations

import json
import re
import unicodedata
from collections.abc import Callable
from pathlib import Path
from typing import Any

from PySide6.QtCore import Qt, QIODevice, QMarginsF, QPointF, QSaveFile, QTimer
from PySide6.QtGui import QFontDatabase, QFontMetricsF, QPageLayout, QPageSize, QPainter, QPdfWriter, QTextCursor
from PySide6.QtWidgets import (
    QComboBox,
    QDialog,
    QDialogButtonBox,
    QFileDialog,
    QFormLayout,
    QHBoxLayout,
    QInputDialog,
    QLabel,
    QLineEdit,
    QMessageBox,
    QPlainTextEdit,
    QPushButton,
    QTabWidget,
    QVBoxLayout,
    QWidget,
)

from ...i18n import N_, tr
from . import program
from .development import StoryTab
from .entities import EntityTab
from .history import HistoryDialog
from .links import links
from .scenes import SceneTab
from .storyboard import StoryboardDialog

MAX_SOURCE_BYTES = 5 * 1024 * 1024  # cfa4-screenplay's own limit
MAX_JSON_BYTES = 32 * 1024 * 1024  # the CLI's own limit; it reports a larger file
MAX_LISTED_LOSSES = 12
PROFILES = (
    ("FEATURE", "Feature film"),
    ("TV_MOVIE", "TV movie"),
    ("EPISODIC", "Series episode"),
    ("COMMERCIAL", "Commercial"),
    ("LIVE_BROADCAST", "Live broadcast"),
    ("SHORT", "Short film"),
    ("SERIES", "Series"),
    ("DOCUMENTARY", "Documentary"),
    ("MUSIC_VIDEO", "Music video"),
    ("ANIMATION", "Animation"),
    ("GAME_STORY", "Game story"),
    ("INTERACTIVE", "Interactive"),
    ("OTHER", "Other"),
)


# the languages' own names; not translated
LANGUAGES = (
    ("", "—"),
    ("hu", "Magyar"),
    ("en", "English"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("es", "Español"),
    ("it", "Italiano"),
    ("ja", "日本語"),
)


def type_box(current: str) -> QComboBox:
    box = QComboBox()
    for value, label in PROFILES:
        box.addItem(tr(label), value)
    box.setCurrentIndex(max(0, box.findData(current)))
    return box


def language_box(current: str) -> QComboBox:
    box = QComboBox()
    for value, label in LANGUAGES:
        box.addItem(label, value)
    if box.findData(current) < 0:
        box.addItem(current, current)
    box.setCurrentIndex(box.findData(current))
    return box


class SettingsDialog(QDialog):
    """Project type and language of an existing screenplay."""

    def __init__(self, parent: QWidget, profile: str, language: str) -> None:
        super().__init__(parent)
        self.setObjectName("studio.screenplay.settings.dialog")
        self.setWindowTitle(tr("Screenplay settings"))
        self.profile = type_box(profile)
        self.profile.setObjectName("studio.screenplay.settings.profile")
        self.language = language_box(language)
        self.language.setObjectName("studio.screenplay.settings.language")
        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        form = QFormLayout(self)
        form.addRow(tr("Type"), self.profile)
        form.addRow(tr("Language"), self.language)
        form.addRow(buttons)


class SceneCardDialog(QDialog):
    """What the writer notes about one scene: its function, state and a comment."""

    def __init__(self, parent: QWidget, heading: str, card: dict[str, Any]) -> None:
        super().__init__(parent)
        self.setObjectName("studio.screenplay.scene.card.dialog")
        self.setWindowTitle(tr("Scene card"))
        self.function = QLineEdit(str(card.get("function", "")))
        self.function.setObjectName("studio.screenplay.scene.card.function")
        self.state = QLineEdit(str(card.get("state", "")))
        self.state.setObjectName("studio.screenplay.scene.card.state")
        self.comment = QPlainTextEdit(str(card.get("comment", "")))
        self.comment.setObjectName("studio.screenplay.scene.card.comment")
        self.comment.setTabChangesFocus(True)
        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        form = QFormLayout(self)
        title = QLabel(heading)
        title.setWordWrap(True)
        title.setTextFormat(Qt.TextFormat.PlainText)
        form.addRow(title)
        form.addRow(tr("Scene function"), self.function)
        form.addRow(tr("Scene state"), self.state)
        form.addRow(tr("Comment"), self.comment)
        form.addRow(buttons)

    def card(self) -> dict[str, str]:
        return {"function": self.function.text().strip(), "state": self.state.text().strip(), "comment": self.comment.toPlainText().strip()}


def story_id(name: str) -> str:
    """A story id (``[A-Za-z0-9._-]``, at most 80 characters) from the name the user typed."""
    plain = unicodedata.normalize("NFKD", name).encode("ascii", "ignore").decode("ascii")
    return re.sub(r"[^A-Za-z0-9._]+", "-", plain).strip("-.")[:80] or "screenplay"


def read_source(path: Path) -> str:
    """A Fountain, FDX or CFA4 JSON file, bounded. Raises OSError or ValueError."""
    json_file = path.suffix.lower() == ".json"
    with path.open("rb") as file:
        data = file.read((MAX_JSON_BYTES if json_file else MAX_SOURCE_BYTES) + 1)
    if not json_file and len(data) > MAX_SOURCE_BYTES:
        raise ValueError(tr("The file is larger than 5 MiB."))
    return data.decode("utf-8-sig")


def write_file(path: str, text: str) -> None:
    """Atomic: a failed write leaves the old file."""
    file = QSaveFile(path)
    if not file.open(QIODevice.OpenModeFlag.WriteOnly):
        raise OSError(file.errorString())
    file.write(text.encode("utf-8"))
    if not file.commit():
        raise OSError(file.errorString())


def write_pdf(path: str, text: str) -> None:
    """The text export's lines on A4 pages in the system's monospaced font; atomic."""
    file = QSaveFile(path)
    if not file.open(QIODevice.OpenModeFlag.WriteOnly):
        raise OSError(file.errorString())
    writer = QPdfWriter(file)
    writer.setResolution(72)
    writer.setPageSize(QPageSize(QPageSize.PageSizeId.A4))
    writer.setPageMargins(QMarginsF(72, 72, 72, 72), QPageLayout.Unit.Point)
    painter = QPainter()
    if not painter.begin(writer):
        file.cancelWriting()
        raise OSError(file.errorString())
    font = QFontDatabase.systemFont(QFontDatabase.SystemFont.FixedFont)
    font.setPointSize(11)
    painter.setFont(font)
    metrics = QFontMetricsF(font, writer)
    bottom = writer.pageLayout().paintRectPixels(writer.resolution()).height()
    y = metrics.ascent()
    for line in text.rstrip("\n").split("\n"):
        forced = line.startswith("\f")  # the text export's page break
        line = line.removeprefix("\f")
        if forced or y + metrics.descent() > bottom:
            if not writer.newPage():
                painter.end()
                file.cancelWriting()
                raise OSError(file.errorString())
            y = metrics.ascent()
        painter.drawText(QPointF(0, y), line)
        y += metrics.lineSpacing()
    painter.end()
    if not file.commit():
        raise OSError(file.errorString())


# plan 29.2, new project: an empty screenplay or one that starts from a story outline
TEMPLATES: dict[str, tuple[str, ...]] = {"": (), "three_act": (N_("Act I: Setup"), N_("Act II: Confrontation"), N_("Act III: Resolution"))}


class NewScreenplayDialog(QDialog):
    def __init__(self, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setObjectName("studio.screenplay.dialog")
        self.setWindowTitle(tr("New screenplay"))
        self.name = QLineEdit()
        self.name.setObjectName("studio.screenplay.dialog.name")
        self.name.setMaxLength(120)
        self.profile = type_box("FEATURE")
        self.profile.setObjectName("studio.screenplay.dialog.profile")
        self.language = language_box("")
        self.language.setObjectName("studio.screenplay.dialog.language")
        self.template = QComboBox()
        self.template.setObjectName("studio.screenplay.dialog.template")
        self.template.addItem(tr("Empty screenplay"), "")
        self.template.addItem(tr("Three-act structure"), "three_act")
        self.source = QLineEdit()
        self.source.setObjectName("studio.screenplay.dialog.source")
        self.source.setPlaceholderText(tr("Empty screenplay"))
        browse = QPushButton(tr("Browse…"))
        browse.clicked.connect(self._browse)
        row = QHBoxLayout()
        row.addWidget(self.source)
        row.addWidget(browse)
        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        ok = buttons.button(QDialogButtonBox.StandardButton.Ok)
        ok.setEnabled(False)
        self.name.textChanged.connect(lambda text: ok.setEnabled(bool(text.strip())))
        form = QFormLayout(self)
        form.addRow(tr("Name"), self.name)
        form.addRow(tr("Type"), self.profile)
        form.addRow(tr("Language"), self.language)
        form.addRow(tr("Template"), self.template)
        form.addRow(tr("Import file"), row)
        form.addRow(buttons)

    def _browse(self) -> None:
        path, _ = QFileDialog.getOpenFileName(self, tr("Import file"), "", "Fountain, FDX, CFA4 JSON (*.fountain *.txt *.fdx *.json)")
        if path:
            self.source.setText(path)
            if not self.name.text():
                self.name.setText(Path(path).stem)


class ScreenplayPanel(QWidget):
    AUTOSAVE_MS = 30_000  # after the last keystroke

    def __init__(self, host: Any) -> None:
        super().__init__()
        self._host = host
        self.story = ""
        self.branch = ""
        self.head = 0
        self.doc: dict[str, Any] | None = None
        self.content_hash = ""
        self._saved_text = ""
        self._saving = -1  # the selection a save is running for
        self._generation = 0  # replies for an earlier selection are dropped
        self._loaded_list = False
        self.history_dialog: HistoryDialog | None = None
        self.setObjectName("studio.screenplay.panel")

        self.stories = self._combo("studio.screenplay.list", self._story_chosen)
        self.branches = self._combo("studio.screenplay.branch", self._branch_chosen)
        top = QHBoxLayout()
        top.addWidget(self.stories, 2)
        top.addWidget(self.branches, 1)

        buttons = QHBoxLayout()
        self.new_button = self._button(buttons, "studio.screenplay.new_button", "New…", self.new_screenplay)
        self.refresh_button = self._button(buttons, "studio.screenplay.refresh", "Refresh", self.refresh)
        self.branch_button = self._button(buttons, "studio.screenplay.fork", "New branch…", self.new_branch)
        self.history_button = self._button(buttons, "studio.screenplay.history_button", "History…", self.history)
        self.settings_button = self._button(buttons, "studio.screenplay.settings_button", "Settings…", self.settings)
        self.export_button = self._button(buttons, "studio.screenplay.export", "Export…", self.export)
        self.save_button = self._button(buttons, "studio.screenplay.save", "Save", self.save)

        self.editor = QPlainTextEdit()
        self.editor.setObjectName("studio.screenplay.text")
        self.editor.setFont(QFontDatabase.systemFont(QFontDatabase.SystemFont.FixedFont))
        self.editor.textChanged.connect(self._update_buttons)
        self.autosave_timer = QTimer(self)
        self.autosave_timer.setSingleShot(True)
        self.autosave_timer.setInterval(self.AUTOSAVE_MS)
        self.autosave_timer.timeout.connect(self.autosave)
        self.editor.textChanged.connect(lambda: self.autosave_timer.start())
        self.status = QLabel()
        self.status.setObjectName("studio.screenplay.status")
        self.status.setWordWrap(True)

        self.tabs = QTabWidget()
        self.tabs.setObjectName("studio.screenplay.tabs")
        self.tabs.addTab(self.editor, tr("Text"))
        self.development = StoryTab(self.save_development, self._update_buttons)
        self.tabs.addTab(self.development, tr("Story"))
        self.scenes = SceneTab(self.move_scene, self.show_scene, self.number_scenes, self.scene_card, self.storyboard)
        self.tabs.addTab(self.scenes, tr("Scenes"))
        self.entities: dict[str, EntityTab] = {}
        for kind, label in (("CHARACTER", "Characters"), ("LOCATION", "Locations"), ("PROP", "Props")):
            tab = EntityTab(kind, self._call, self._show, self._ask_discard_profile)
            self.entities[kind] = tab
            self.tabs.addTab(tab, tr(label))

        layout = QVBoxLayout(self)
        layout.addLayout(top)
        layout.addWidget(self.tabs, 1)
        layout.addWidget(self.status)
        layout.addLayout(buttons)
        self._update_buttons()

    def _combo(self, name: str, slot: Callable[[int], None]) -> QComboBox:
        combo = QComboBox()
        combo.setObjectName(name)
        combo.activated.connect(slot)
        return combo

    def _button(self, row: QHBoxLayout, name: str, label: str, slot: Callable[[], None]) -> QPushButton:
        button = QPushButton(tr(label))
        button.setObjectName(name)
        button.clicked.connect(lambda _checked=False: slot())
        row.addWidget(button)
        return button

    # ----- state -----
    @property
    def dirty(self) -> bool:
        return self.doc is not None and self.editor.toPlainText() != self._saved_text

    def _update_buttons(self) -> None:
        loaded = self.doc is not None
        stored = loaded and self.head > 0  # revisions exist
        settled = stored and not self.dirty and not self.development.dirty
        self.editor.setEnabled(loaded)
        self.save_button.setEnabled(self.dirty)
        self.branch_button.setEnabled(settled)
        self.export_button.setEnabled(settled)
        self.settings_button.setEnabled(settled)
        self.history_button.setEnabled(settled)
        self.scenes.set_movable(settled)
        self.development.set_allowed(stored, stored and not self.dirty)

    def _show(self, message: str, error: bool = False) -> None:
        self.status.setText(message)
        if error:
            self._host.log(message, error=True)

    def _may_discard(self) -> bool:
        if not self.dirty and not self.development.dirty and not any(tab.dirty for tab in self.entities.values()):
            return True
        return self._ask(tr("Discard the unsaved changes of the screenplay?"))

    def _ask_discard_profile(self) -> bool:
        return self._ask(tr("Discard the unsaved changes of the profile?"))

    def _ask(self, question: str) -> bool:
        answer = QMessageBox.question(
            self,
            tr("Unsaved changes"),
            question,
            QMessageBox.StandardButton.Discard | QMessageBox.StandardButton.Cancel,
            QMessageBox.StandardButton.Cancel,
        )
        return answer == QMessageBox.StandardButton.Discard

    def _confirm_losses(self, losses: list[dict[str, str]]) -> bool:
        lines = [f"{loss.get('at', '')}: {loss.get('reason', '')}" for loss in losses[:MAX_LISTED_LOSSES]]
        if len(losses) > MAX_LISTED_LOSSES:
            lines.append("…")
        text = tr("Some content cannot be carried over completely:") + "\n\n" + "\n".join(lines)
        answer = QMessageBox.question(
            self,
            tr("Lossy conversion"),
            text + "\n\n" + tr("Continue anyway?"),
            QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No,
            QMessageBox.StandardButton.No,
        )
        return answer == QMessageBox.StandardButton.Yes

    # ----- engine and program -----
    def _call(
        self,
        method: str,
        params: dict[str, Any],
        done: Callable[[dict[str, Any]], None],
        *,
        any_selection: bool = False,
        on_fail: Callable[[], None] | None = None,
    ) -> None:
        """``any_selection``: the reply is used even if another screenplay was opened meanwhile."""
        generation = None if any_selection else self._generation

        def reply(result: Any, _binary: bytes | None = None) -> None:
            if generation in (None, self._generation) and isinstance(result, dict):
                done(result)

        def failed(message: str) -> None:
            if on_fail is not None:
                on_fail()
            if generation in (None, self._generation):
                self._show(message, error=True)

        self._host.engine.call(method, params, reply, failed)

    def _convert(
        self,
        args: list[str],
        stdin: str,
        done: Callable[[dict[str, Any]], None],
        allow_loss: bool = False,
        on_fail: Callable[[], None] | None = None,
        ask: bool = True,
    ) -> None:
        """Run the program; a lossy conversion is repeated only if the user agrees."""
        generation = self._generation

        def reply(result: dict[str, Any]) -> None:
            if generation == self._generation:
                done(result)

        def failed(code: str, message: str, losses: list[dict[str, str]]) -> None:
            if generation != self._generation:
                return
            if code == "FIDELITY" and not allow_loss:
                if not ask:
                    message = tr("Not saved automatically: use Save to review what would be lost.")
                elif self._confirm_losses(losses):
                    self._convert(args, stdin, done, allow_loss=True, on_fail=on_fail)
                    return
                else:
                    message = ""
            if on_fail is not None:
                on_fail()
            if message:
                self._show(message, error=ask)

        program.run(self, [*args, *(["--allow-loss"] if allow_loss else [])], stdin, reply, failed)

    # ----- loading -----
    def shown(self, visible: bool) -> None:
        if visible and not self._loaded_list:
            self.refresh()

    def refresh(self) -> None:
        def listed(result: dict[str, Any]) -> None:
            self._loaded_list = True
            self.stories.clear()
            for row in result.get("screenplays") or []:
                self.stories.addItem(str(row.get("storyId", "")))
            self.stories.setCurrentIndex(self.stories.findText(self.story))

        self._call("story.screenplay.list", {}, listed, any_selection=True)

    def _story_chosen(self, _index: int) -> None:
        chosen = self.stories.currentText()
        if chosen != self.story and self._may_discard():
            self.open(chosen)
        else:
            self.stories.setCurrentIndex(self.stories.findText(self.story))

    def _branch_chosen(self, _index: int) -> None:
        chosen = self.branches.currentText()
        if chosen != self.branch and self._may_discard():
            self.open(self.story, chosen)
        else:
            self.branches.setCurrentIndex(self.branches.findText(self.branch))

    def open(self, story: str, branch: str = "") -> None:
        """Load the head of ``branch`` (default: ``main``, else the first one)."""
        self._generation += 1
        self.story, self.branch, self.doc = story, "", None
        self.head, self._saved_text = 0, ""
        self.editor.clear()
        self.branches.clear()
        for tab in self.entities.values():
            tab.clear()
        self.scenes.set_scenes([])
        self.development.set_development({})
        self._update_buttons()
        self.stories.setCurrentIndex(self.stories.findText(story))

        def branches(result: dict[str, Any]) -> None:
            names = [str(row.get("branchId", "")) for row in result.get("branches") or []]
            if not names:
                self._start_script(story)
                return
            self.branches.addItems(names)
            name = branch if branch in names else ("main" if "main" in names else names[0])
            self.branches.setCurrentText(name)
            self._load(name)

        self._call("story.branch.list", {"storyId": story}, branches)

    def _start_script(self, story: str) -> None:
        """A screenplay that only holds the project's cast: an empty script, and the first
        save creates its ``main`` branch."""

        def empty(reply: dict[str, Any]) -> None:
            self.branch, self.doc, self.head = "main", reply["document"], 0
            self._update_buttons()
            self._index()

        self._convert(["new", "--story-id", story, "--profile", "FEATURE"], "", empty)

    def _load(self, branch: str) -> None:
        def loaded(result: dict[str, Any]) -> None:
            doc = result.get("doc")
            if not isinstance(doc, dict):
                return

            def exported(reply: dict[str, Any]) -> None:
                self.branch, self.doc = branch, doc
                self.head = int(result.get("revision", 0))
                self.content_hash = str(result.get("contentHash", ""))
                self.editor.setPlainText(str(reply.get("text", "")))
                self._saved_text = self.editor.toPlainText()
                self.development.set_development(doc.get("development") or {})
                self._update_buttons()
                message = tr("Revision {number}").replace("{number}", str(self.head))
                losses = (reply.get("receipt") or {}).get("losses") or []
                if any(loss.get("at") not in ("story development", "scene cards", "storyboard") for loss in losses):
                    message += " – " + tr("some formatting is not visible in the text")
                self._show(message)
                self._index()

            # showing the text loses nothing: what it cannot express is kept on save
            self._convert(["export", "--format", "fountain"], json.dumps(doc), exported, allow_loss=True)

        self._call("story.revision.load", {"storyId": self.story, "branchId": branch}, loaded)

    def history(self) -> None:
        """Show the saved revisions of the branch; restoring one saves it as a new revision."""
        if self.doc is None or self.dirty or self.development.dirty:
            return
        story, head, branch = self.story, self.head, self.branch

        def load(number: int, done: Callable[[dict[str, Any], str, str], None]) -> None:
            def loaded(result: dict[str, Any]) -> None:
                doc = result.get("doc")
                if isinstance(doc, dict):
                    self._convert(
                        ["export", "--format", "fountain"],
                        json.dumps(doc),
                        lambda reply: done(doc, str(result.get("contentHash", "")), str(reply.get("text", ""))),
                        allow_loss=True,
                    )

            self._call("story.revision.load", {"storyId": story, "branchId": branch, "revision": number}, loaded)

        def restore(doc: dict[str, Any], content_hash: str) -> None:
            if self.dirty or self.development.dirty or (self.story, self.branch) != (story, branch):
                return
            params = {
                "storyId": story,
                "branchId": branch,
                "expectedHead": head,
                "doc": doc,
                "contentHash": content_hash,
            }
            self._call("story.revision.save", params, lambda _result: self._load(branch))

        def listed(result: dict[str, Any]) -> None:
            numbers = [int(r["revision"]) for r in result.get("revisions") or []]
            self.history_dialog = HistoryDialog(self, numbers, head, load, restore)
            self.history_dialog.open()

        self._call("story.revision.list", {"storyId": story, "branchId": branch}, listed)

    def settings(self) -> None:
        if self.doc is None or self.dirty or self.development.dirty:
            return
        profile, language = str(self.doc.get("profile", "")), str(self.doc.get("language", ""))
        dialog = SettingsDialog(self, profile, language)
        if dialog.exec() == QDialog.DialogCode.Accepted:
            self.change_settings(str(dialog.profile.currentData()), str(dialog.language.currentData()))

    def change_settings(self, profile: str, language: str) -> None:
        """Save another project type or language as a new revision."""
        if self.doc is None or self.dirty or self.development.dirty:
            return
        head, branch = self.head, self.branch

        def changed(reply: dict[str, Any]) -> None:
            if self.dirty:  # typed meanwhile: keep it
                return
            params = {
                "storyId": self.story,
                "branchId": branch,
                "expectedHead": head,
                "doc": reply["document"],
                "contentHash": reply["contentHash"],
            }
            self._call("story.revision.save", params, lambda _result: self._load(branch))

        args = ["settings", "--profile", profile, "--language", language]
        self._convert(args, json.dumps(self.doc), changed)

    def save_development(self, development: dict[str, Any]) -> None:
        """Save the story development as a new revision of the screenplay."""
        if self.doc is None or self.dirty:
            return
        story, head, branch = self.story, self.head, self.branch

        def developed(reply: dict[str, Any]) -> None:
            def saved(result: dict[str, Any]) -> None:
                self.doc, self.content_hash = reply["document"], str(reply["contentHash"])
                self.head = int(result.get("revision", head + 1))
                # what was typed while saving stays unsaved in the tab
                if self.development.development() == development:
                    self.development.set_development(self.doc.get("development") or {})
                self._update_buttons()
                self._show(tr("Revision {number}").replace("{number}", str(self.head)))

            params = {
                "storyId": story,
                "branchId": branch,
                "expectedHead": head,
                "doc": reply["document"],
                "contentHash": reply["contentHash"],
            }
            self._call("story.revision.save", params, saved)

        self._convert(["develop"], json.dumps({"base": self.doc, "development": development}), developed)

    def move_scene(self, scene_id: str, by: int) -> None:
        """Save the screenplay with one scene moved, as a new revision."""
        self._change_scenes(["move-scene", "--scene-id", scene_id, "--by", str(by)])

    def number_scenes(self) -> None:
        """Save the screenplay with a number on every scene; existing numbers stay."""
        self._change_scenes(["number-scenes"])

    def scene_card(self, scene: dict[str, Any]) -> None:
        if self.doc is None or self.dirty or self.development.dirty:
            return
        dialog = SceneCardDialog(self, str(scene["heading"]), scene.get("card") or {})
        if dialog.exec() == QDialog.DialogCode.Accepted and dialog.card() != {k: str((scene.get("card") or {}).get(k, "")) for k in dialog.card()}:
            self.set_scene_card(str(scene["id"]), dialog.card())

    def set_scene_card(self, scene_id: str, card: dict[str, str]) -> None:
        """Save another card of one scene as a new revision."""
        self._change_scenes(["scene-card", "--scene-id", scene_id], {"card": card})

    def storyboard(self, row: dict[str, Any]) -> None:
        """Edit the shots of one scene and save them as a new revision."""
        if self.doc is None or self.dirty or self.development.dirty:
            return
        scene = next((s for s in self.doc.get("scenes") or [] if s.get("id") == row["id"]), None)
        if scene is None:
            return
        dialog = StoryboardDialog(self, scene, row)
        if dialog.exec() == QDialog.DialogCode.Accepted:
            self.set_shots(str(row["id"]), dialog.result_shots())

    def set_shots(self, scene_id: str, shots: list[dict[str, Any]]) -> None:
        self._change_scenes(["shots", "--scene-id", scene_id], {"shots": shots})

    def _change_scenes(self, args: list[str], extra: dict[str, Any] | None = None) -> None:
        if self.doc is None or self.dirty or self.development.dirty:
            return
        head, branch = self.head, self.branch

        def moved(reply: dict[str, Any]) -> None:
            if self.dirty or self.development.dirty:  # typed meanwhile: keep it, do not move
                return

            def saved(_result: dict[str, Any]) -> None:
                self._load(branch)

            params = {
                "storyId": self.story,
                "branchId": branch,
                "expectedHead": head,
                "doc": reply["document"],
                "contentHash": reply["contentHash"],
            }
            self._call("story.revision.save", params, saved)

        request = self.doc if extra is None else {"base": self.doc, **extra}
        self._convert(args, json.dumps(request), moved)

    def show_scene(self, heading: str, nth: int) -> None:
        """Put the cursor on the ``nth`` (from 0) line of the text that holds ``heading``."""
        block = self.editor.document().begin()
        while block.isValid():
            if block.text().strip().lstrip(".").casefold() == heading.strip().casefold():
                if nth == 0:
                    self.editor.setTextCursor(QTextCursor(block))
                    self.tabs.setCurrentWidget(self.editor)
                    self.editor.centerCursor()
                    self.editor.setFocus()
                    return
                nth -= 1
            block = block.next()

    def _index(self) -> None:
        """Fill the character, location and prop lists of the loaded revision."""
        if self.doc is None:
            return
        headings = {str(s.get("id")): str(s.get("heading", "")) for s in self.doc.get("scenes") or []}

        def indexed(found: dict[str, Any]) -> None:
            self.scenes.set_scenes(found.get("scenes") or [])
            of_characters, of_locations = links(found.get("scenes") or [])
            self.entities["CHARACTER"].set_links(of_characters)
            self.entities["LOCATION"].set_links(of_locations)

            def listed(result: dict[str, Any]) -> None:
                rows = result.get("entities") or []
                for kind, key in (("CHARACTER", "characters"), ("LOCATION", "locations"), ("PROP", "")):
                    names = [
                        (str(e["name"]), [headings.get(str(s), str(s)) for s in e["scenes"]])
                        for e in found.get(key) or []
                    ]
                    stored = [str(r["entityId"]) for r in rows if r.get("kind") == kind]
                    self.entities[kind].set_entries(self.story, names, stored)

            self._call("story.entity.list", {"storyId": self.story}, listed)

        self._convert(["index"], json.dumps(self.doc), indexed)

    # ----- changes -----
    def new_screenplay(self) -> None:
        if not self._may_discard():
            return
        dialog = NewScreenplayDialog(self)
        if dialog.exec() != QDialog.DialogCode.Accepted:
            return
        name = dialog.name.text().strip()
        source = dialog.source.text().strip()
        self.create_screenplay(
            name,
            str(dialog.profile.currentData()),
            Path(source) if source else None,
            str(dialog.language.currentData()),
            str(dialog.template.currentData()),
        )

    def create_screenplay(self, name: str, profile: str, source: Path | None = None, language: str = "", template: str = "") -> None:
        new_id = story_id(name)
        args = ["--story-id", new_id, "--profile", profile]
        if language:
            args += ["--language", language]
        stdin = ""
        if source is None:
            args = ["new", *args]
        else:
            try:
                stdin = read_source(source)
            except (OSError, ValueError) as error:
                self._show(str(error), error=True)
                return
            suffix = source.suffix.lower()
            if suffix == ".json":
                args = ["check"]  # our own document: validated, not converted
            else:
                args = ["import", "--format", "fdx" if suffix == ".fdx" else "fountain", *args]

        def stored(reply: dict[str, Any]) -> None:
            def created(_result: dict[str, Any]) -> None:
                self.refresh()
                self.open(new_id)

            params = {"storyId": new_id, "doc": reply["document"], "contentHash": reply["contentHash"]}
            self._call("story.screenplay.create", params, created)

        def converted(reply: dict[str, Any]) -> None:
            doc = reply["document"]
            copied = source is not None and source.suffix.lower() == ".json"
            if copied:  # a new screenplay with the file's content, type and language
                doc.update(story_id=new_id, branch_id="main", revision=1)
            notes = doc.get("development", {}).get("notes")
            acts = () if notes else TEMPLATES.get(template, ())
            if doc.get("title_lines") and not acts and not copied:
                stored(reply)
                return
            if not doc.get("title_lines"):
                doc["title_lines"] = ["Title: " + " ".join(name.split())]
            if acts:
                doc["development"] = {"notes": [{"kind": "ACT", "title": tr(act), "text": ""} for act in acts]}
            self._convert(["check"], json.dumps(doc), stored)

        self._convert(args, stdin, converted)

    def autosave(self) -> None:
        """Save what was typed, without ever opening a dialog."""
        self.save(ask=False)

    def save(self, ask: bool = True) -> None:
        if not self.dirty or self._saving == self._generation:
            return
        self._saving = self._generation
        text = self.editor.toPlainText()
        head, branch = self.head, self.branch

        def revised(reply: dict[str, Any]) -> None:
            def saved(result: dict[str, Any]) -> None:
                self.doc, self.content_hash = reply["document"], str(reply["contentHash"])
                self.head = int(result.get("revision", head + 1))
                self._saved_text = text
                self._saving = -1
                self._update_buttons()
                self._show(tr("Revision {number}").replace("{number}", str(self.head)))
                self._index()

            params = {
                "storyId": self.story,
                "branchId": branch,
                "expectedHead": head,
                "doc": reply["document"],
                "contentHash": reply["contentHash"],
            }
            if head:
                self._call("story.revision.save", params, saved, on_fail=done)
                return

            def created(result: dict[str, Any]) -> None:
                saved(result)
                self.open(self.story, branch)  # lists the new branch

            del params["expectedHead"]
            self._call("story.screenplay.create", params, created, on_fail=done)

        def done() -> None:
            self._saving = -1

        if head:
            request = json.dumps({"base": self.doc, "fountain": text})
            self._convert(["revise"], request, revised, on_fail=done, ask=ask)
        else:  # the first revision is an import: there is nothing to revise
            args = ["import", "--format", "fountain", "--story-id", self.story, "--profile", "FEATURE"]
            self._convert(args, text, revised, on_fail=done, ask=ask)

    def new_branch(self) -> None:
        if self.doc is None or self.dirty:
            return
        name, ok = QInputDialog.getText(self, tr("New branch"), tr("Name"))
        if ok and name.strip():
            self.fork(story_id(name.strip()))

    def fork(self, name: str) -> None:
        parent, parent_hash = self.branch, self.content_hash

        def forked(reply: dict[str, Any]) -> None:
            params = {
                "storyId": self.story,
                "branchId": name,
                "parentBranch": parent,
                "parentSha256": parent_hash,
                "doc": reply["document"],
                "contentHash": reply["contentHash"],
            }
            self._call("story.branch.fork", params, lambda _result: self.open(self.story, name))

        self._convert(["fork", "--branch-id", name], json.dumps(self.doc), forked)

    def export(self) -> None:
        if self.doc is None or self.dirty:
            return
        filters = {"Fountain (*.fountain)": "fountain", "FDX (*.fdx)": "fdx", "CFA4 JSON (*.json)": "json"}
        filters |= {"Text (*.txt)": "text", "PDF (*.pdf)": "pdf"}
        path, chosen = QFileDialog.getSaveFileName(self, tr("Export…"), self.story, ";;".join(filters))
        if not path:
            return
        form = filters.get(chosen, "fountain")
        suffix = "txt" if form == "text" else form
        if not path.lower().endswith(f".{suffix}"):
            path = f"{path}.{suffix}"
        self.export_to(path, form)

    def export_to(self, path: str, form: str) -> None:
        def write(text: str) -> None:
            try:
                write_file(path, text)
            except OSError as error:
                self._show(str(error), error=True)
                return
            self._show(tr("Exported to {path}").replace("{path}", path))

        def render(text: str) -> None:
            try:
                write_pdf(path, text)
            except OSError as error:
                self._show(str(error), error=True)
                return
            self._show(tr("Exported to {path}").replace("{path}", path))

        if form == "pdf":
            self._convert(["export", "--format", "text"], json.dumps(self.doc), lambda reply: render(str(reply["text"])))
        elif form == "json":
            write(json.dumps(self.doc, ensure_ascii=False, indent=2) + "\n")
        else:
            self._convert(["export", "--format", form], json.dumps(self.doc), lambda reply: write(str(reply["text"])))
