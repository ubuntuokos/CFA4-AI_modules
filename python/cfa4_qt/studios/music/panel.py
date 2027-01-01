# SPDX-License-Identifier: GPL-3.0-or-later
"""The Music Studio panel. The project is a ``.cfamusic`` file; every change goes through
``cfa4-music-compose``, which adds versions and never rewrites one. MIDI, score and mixing are
edited in the editor's own panels (ADR 0021)."""

from __future__ import annotations

import json
import tempfile
import uuid
from collections.abc import Callable
from pathlib import Path
from typing import Any

from PySide6.QtCore import QSettings, Qt
from PySide6.QtWidgets import (
    QComboBox,
    QDialog,
    QDialogButtonBox,
    QDoubleSpinBox,
    QFileDialog,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QListWidget,
    QListWidgetItem,
    QPlainTextEdit,
    QPushButton,
    QVBoxLayout,
    QWidget,
)

from ...i18n import tr
from . import program
from .generate import GenerateDialog
from .timeline import place_on_timeline

SUFFIX = ".cfamusic"
# The seven ways to start a music project (CFA4-MUSIC-COMPOSITION-001 2.1).
START_MODES = (
    ("new_composition", "New composition"),
    ("instrumental", "Instrumental music"),
    ("vocal_song", "Vocal song"),
    ("lyrics_and_music", "Lyrics and music"),
    ("continuation", "Continue an existing work"),
    ("rework", "Rework an existing work"),
    ("imported_recording", "Edit an imported recording"),
)
KINDS = {
    ".wav": "audio",
    ".flac": "audio",
    ".mp3": "audio",
    ".ogg": "audio",
    ".mid": "midi",
    ".midi": "midi",
    ".musicxml": "music_xml",
    ".mxl": "music_xml",
    ".xml": "music_xml",
    ".abc": "abc",
}


def _kind(name: str) -> str:
    return KINDS.get(Path(name).suffix.lower(), "audio")


class NewProjectDialog(QDialog):
    def __init__(self, parent: QWidget) -> None:
        super().__init__(parent)
        self.setWindowTitle(tr("New music project"))
        self.title = QLineEdit()
        self.title.setObjectName("music.new.title")
        self.mode = QComboBox()
        self.mode.setObjectName("music.new.mode")
        for value, label in START_MODES:
            self.mode.addItem(tr(label), value)
        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        form = QFormLayout(self)
        form.addRow(tr("Title:"), self.title)
        form.addRow(tr("Start with:"), self.mode)
        form.addRow(buttons)


class MusicPanel(QWidget):
    def __init__(self, host: Any) -> None:
        super().__init__()
        self.host = host
        self.path: Path | None = None
        self.project: dict[str, Any] = {}
        self.busy = False

        self.name = QLabel(tr("No music project is open."))
        self.version = self._named(QComboBox(), "music.version")
        self.version.activated.connect(self._select)
        self.label = self._named(QLineEdit(), "music.label")
        self.tempo = self._named(QDoubleSpinBox(), "music.tempo")
        self.tempo.setRange(1.0, 1000.0)
        self.tempo.setValue(120.0)
        self.key = self._named(QLineEdit(), "music.key")
        self.lyrics = self._named(QPlainTextEdit(), "music.lyrics")
        self.assets = self._named(QListWidget(), "music.assets")

        self.new_button = self._button("music.new", "New Project…", self.new_project)
        self.open_button = self._button("music.open", "Open…", self._choose_open)
        self.save_button = self._button("music.save", "Save as New Version", self.save_version)
        self.import_button = self._button("music.import", "Import File…", self._choose_import)
        self.export_button = self._button("music.export", "Export File…", self._choose_export)
        self.video_button = self._button("music.video", "Add to Video…", self._choose_video)
        self.loudness_button = self._button("music.loudness", "Check Loudness", self.check_loudness)

        self.generate_button = self._button("music.generate", "Generate", self._choose_generate)
        self.generate_button.setText(f"{tr('Generate')}…")

        top = QHBoxLayout()
        top.addWidget(self.new_button)
        top.addWidget(self.open_button)
        form = QFormLayout()
        form.addRow(tr("Version:"), self.version)
        form.addRow(tr("Label:"), self.label)
        form.addRow(tr("Tempo (BPM):"), self.tempo)
        form.addRow(tr("Musical key:"), self.key)
        form.addRow(tr("Lyrics:"), self.lyrics)
        files = QHBoxLayout()
        files.addWidget(self.import_button)
        files.addWidget(self.export_button)
        files.addWidget(self.video_button)
        files.addWidget(self.loudness_button)
        layout = QVBoxLayout(self)
        layout.addLayout(top)
        layout.addWidget(self.name)
        layout.addLayout(form)
        layout.addWidget(self.save_button)
        layout.addWidget(self.generate_button)
        layout.addWidget(self.assets)
        layout.addLayout(files)
        self.assets.currentRowChanged.connect(lambda _row: self._enable())
        self._enable()

    def _named[W: QWidget](self, widget: W, name: str) -> W:
        widget.setObjectName(name)
        return widget

    def _button(self, name: str, text: str, slot: Any) -> QPushButton:
        button = self._named(QPushButton(tr(text)), name)
        button.clicked.connect(lambda _checked=False: slot())
        return button

    def _enable(self) -> None:
        ready = not self.busy
        opened = ready and self.path is not None
        self.new_button.setEnabled(ready)
        self.open_button.setEnabled(ready)
        for widget in (self.version, self.save_button, self.import_button, self.generate_button):
            widget.setEnabled(opened)
        item = self.assets.currentItem()
        self.export_button.setEnabled(opened and item is not None)
        audio = opened and item is not None and _kind(item.text()) == "audio"
        self.video_button.setEnabled(audio)
        self.loudness_button.setEnabled(audio)

    def new_project(self) -> None:
        if self.busy:
            return
        dialog = NewProjectDialog(self)
        if dialog.exec() != QDialog.DialogCode.Accepted:
            return
        title = dialog.title.text().strip() or tr("New music project")
        path, _ = QFileDialog.getSaveFileName(self, tr("New music project"), "", f"CFA4 Music (*{SUFFIX})")
        if path:
            self.create_project(Path(path), title, dialog.mode.currentData())

    def create_project(self, path: Path, title: str, mode: str) -> None:
        if path.suffix != SUFFIX:
            path = path.with_name(path.name + SUFFIX)
        # The file dialog has already asked before an existing file is replaced.
        replace = ["--replace"] if path.exists() else []
        args = ["new", "--id", str(uuid.uuid4()), "--title", title, "--start-mode", mode, *replace, str(path)]
        self._run(path, args)

    def _choose_open(self) -> None:
        path, _ = QFileDialog.getOpenFileName(self, tr("Open…"), "", f"CFA4 Music (*{SUFFIX})")
        if path:
            self.open_project(Path(path))

    def open_project(self, path: Path) -> None:
        self._run(path, ["info", str(path)])

    def save_version(self) -> None:
        if self.path is None:
            return
        data = {
            "label": self.label.text(),
            "tempoMilliBpm": round(self.tempo.value() * 1000),
            "key": self.key.text(),
            "lyrics": self.lyrics.toPlainText(),
        }
        self._run(self.path, ["edit", str(self.path)], json.dumps(data))

    def _select(self, _index: int) -> None:
        if self.path is not None and self.version.currentData() is not None:
            self._run(self.path, ["select", "--version", str(self.version.currentData()), str(self.path)])

    def _choose_import(self) -> None:
        patterns = " ".join(f"*{suffix}" for suffix in KINDS)
        audio = " ".join(f"*{suffix}" for suffix, kind in KINDS.items() if kind == "audio")
        stem = f"Stem ({audio})"
        path, chosen = QFileDialog.getOpenFileName(self, tr("Import File…"), "", f"CFA4 ({patterns});;{stem}")
        if path:
            self.import_file(Path(path), "stem" if chosen == stem else None)

    def import_file(self, source: Path, kind: str | None = None) -> None:
        """``kind`` is ``stem`` for a separated part (MC-11); otherwise the extension tells."""
        if self.path is None:
            return
        kind = kind or _kind(source.name)
        self._run(self.path, ["import", "--kind", kind, str(self.path), str(source)])

    def _choose_export(self) -> None:
        item = self.assets.currentItem()
        if item is None:
            return
        name = Path(item.text()).name
        filters: dict[str, str | None] = {f"{tr('Original file')} (*)": None}
        if _kind(name) == "audio":
            filters["WAV 24 bit (*.wav)"] = "wav"
            filters["FLAC 24 bit (*.flac)"] = "flac"
            filters["MP3 320 kbit/s (*.mp3)"] = "mp3"
        path, chosen = QFileDialog.getSaveFileName(self, tr("Export File…"), name, ";;".join(filters))
        if not path:
            return
        form = filters.get(chosen)
        if form and Path(path).suffix.lower() != f".{form}":
            path = str(Path(path).with_suffix(f".{form}"))
            if Path(path).exists():  # the dialog asked about another name
                self.host.log(tr("The file already exists.") + " " + path, error=True)
                return
        self.export_file(Path(path), form)

    def _choose_video(self) -> None:
        item = self.assets.currentItem()
        if item is None or self.path is None:
            return
        default = self.path.with_name(f"{self.path.stem}-{Path(item.text()).stem}.wav")
        path, _ = QFileDialog.getSaveFileName(self, tr("Add to Video…"), str(default), "WAV 24 bit (*.wav)")
        if not path:
            return
        if Path(path).suffix.lower() != ".wav":
            path += ".wav"
            if Path(path).exists():  # the dialog asked about another name
                self.host.log(tr("The file already exists.") + " " + path, error=True)
                return
        self.add_to_video(Path(path))

    def add_to_video(self, wav: Path) -> None:
        """Write the chosen audio as WAV, import it and place it at the playhead on a new audio
        track. The music project itself does not change and does not depend on the video."""
        self.export_file(wav, "wav", then=lambda: place_on_timeline(self.host, wav.resolve(), self._placed))

    def _placed(self, error: str) -> None:
        self.busy = False
        self.host.log(error or tr("Added to the timeline on a new audio track."), error=bool(error))
        self._enable()

    def check_loudness(self) -> None:
        """BS.1770 / EBU R128 values of the chosen audio, written to the log."""
        item = self.assets.currentItem()
        if self.path is None or item is None:
            return
        asset = str(item.data(Qt.ItemDataRole.UserRole))
        name = item.text()
        self._run(self.path, ["loudness", "--asset", asset, str(self.path)], then=lambda: self._measured(name))

    def _measured(self, name: str) -> None:
        values = self.project.get("loudness", {})

        def shown(key: str) -> str:
            value = values.get(key)
            return "–" if value is None else f"{value:.1f}"

        self.busy = False
        self.host.log(
            f"{name}: {tr('Loudness')} {shown('integratedLufs')} LUFS, "
            f"{tr('true peak')} {shown('truePeakDbtp')} dBTP, {tr('range')} {shown('loudnessRangeLu')} LU"
        )
        self._enable()

    def _choose_generate(self) -> None:
        if self.path is None or self.busy:
            return
        dialog = GenerateDialog(self, QSettings("CFA4", "CFA4-Qt"))
        if dialog.exec() == QDialog.DialogCode.Accepted:
            self.generate(
                dialog.prompt.toPlainText(), dialog.seconds.value(), dialog.model.text(), dialog.library.text()
            )

    def generate(self, prompt: str, seconds: int, model: str, library: str) -> None:
        """A new version with a generated sound, made from the current version by
        ``cfa4-music-generate``. It can take minutes; nothing is overwritten."""
        if self.path is None:
            return
        worker = program.locate(program.WORKER)
        if worker is None:
            self.host.log(f"{tr('The music program is not installed:')} {program.WORKER}", error=True)
            return
        args = ["--worker", str(worker.resolve()), "--model", str(Path(model.strip()).expanduser().resolve())]
        args += ["--library", str(Path(library.strip()).expanduser().resolve()), str(self.path)]
        self.host.log(f"{tr('Generate')}…")
        data = {"prompt": prompt, "durationSeconds": seconds}
        self._run(self.path, args, json.dumps(data), name=program.GENERATE)

    def export_file(self, target: Path, form: str | None = None, then: Callable[[], None] | None = None) -> None:
        """The stored file unchanged, or (``form``) converted to 24 bit ``wav``, ``flac`` or
        320 kbit/s ``mp3``."""
        item = self.assets.currentItem()
        if self.path is None or item is None:
            return
        if form == "mp3":
            self._export_mp3(target, then)
            return
        asset = str(item.data(Qt.ItemDataRole.UserRole))
        convert = ["--format", form] if form else []
        self._run(self.path, ["export", "--asset", asset, *convert, str(self.path), str(target)], then=then)

    def _export_mp3(self, target: Path, then: Callable[[], None] | None) -> None:
        """MP3 is written by the editor engine (its FFmpeg backend), from a temporary WAV."""
        folder = tempfile.TemporaryDirectory(prefix="cfa4-music-")
        wav = Path(folder.name) / "export.wav"

        def finished(error: str = "") -> None:
            folder.cleanup()
            self.busy = False
            self._enable()
            if error:
                self.host.log(error, error=True)
            elif then is not None:
                then()

        def convert() -> None:
            params = {"input": str(wav), "output": str(target.resolve()), "format": "mp3", "wait": True}
            self.host.engine.execute("audio.atracConvert", params, on_reply=lambda *_: finished(), on_error=finished)

        self.export_file(wav, "wav", then=convert)

    def _run(
        self,
        path: Path,
        args: list[str],
        stdin: str = "",
        then: Callable[[], None] | None = None,
        name: str = program.NAME,
    ) -> None:
        if self.busy:
            return
        self.busy = True
        self._enable()

        def done(project: dict[str, Any]) -> None:
            self.busy = False
            self.path = path
            self._show(project)
            if then is not None:
                self.busy = True  # until ``then`` reports back
                self._enable()
                then()

        def failed(message: str) -> None:
            self.busy = False
            self.host.log(message, error=True)
            self._enable()

        program.run(self, args, stdin, done, failed, name)

    def _show(self, project: dict[str, Any]) -> None:
        self.project = project
        self.name.setText(str(project.get("title", "")))
        current = project.get("current")
        self.version.clear()
        shown: dict[str, Any] = {}
        for version in project.get("versions", []):
            self.version.addItem(f"{version['id']}  {version['label']}".rstrip(), version["id"])
            if version["id"] == current:
                shown = version
        self.version.setCurrentIndex(self.version.findData(current))
        self.label.setText(str(shown.get("label", "")))
        self.tempo.setValue(shown.get("tempo_milli_bpm", 120_000) / 1000)
        self.key.setText(str(shown.get("key", "")))
        self.lyrics.setPlainText(str(shown.get("lyrics", "")))
        self.assets.clear()
        for asset in project.get("assets", []):
            item = QListWidgetItem(str(asset["name"]))
            item.setData(Qt.ItemDataRole.UserRole, asset["sha256"])
            if asset.get("kind") == "stem":
                item.setToolTip("Stem")
            self.assets.addItem(item)
        self._enable()
