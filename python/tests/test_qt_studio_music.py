# SPDX-License-Identifier: GPL-3.0-or-later
"""The Music Studio panel against the real ``cfa4-music-compose``.

Skips without PySide6 or without the built program (``cargo build -p cfa4-music-compose``).
"""

from __future__ import annotations

import os
import time
import wave
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
pytest.importorskip("PySide6")

from PySide6.QtWidgets import QApplication  # noqa: E402

from cfa4_qt.studios.music import program, register  # noqa: E402
from cfa4_qt.studios.music.panel import MusicPanel  # noqa: E402

pytestmark = pytest.mark.skipif(program.locate() is None, reason="cfa4-music-compose is not built")


@pytest.fixture(scope="module")
def app() -> QApplication:
    existing = QApplication.instance()
    return existing if isinstance(existing, QApplication) else QApplication([])


class Host:
    def __init__(self) -> None:
        self.errors: list[str] = []

    def log(self, message: str, error: bool = False) -> None:
        self.errors.append(message)


def wait(app: QApplication, panel: MusicPanel) -> None:
    end = time.monotonic() + 20
    while panel.busy and time.monotonic() < end:
        app.processEvents()
        time.sleep(0.01)
    assert not panel.busy


def test_a_project_is_created_reopened_and_its_file_exported(app: QApplication, tmp_path: Path) -> None:
    host = Host()
    panel = MusicPanel(host)
    assert not panel.save_button.isEnabled()
    panel.create_project(tmp_path / "dal", "Első dal", "vocal_song")
    wait(app, panel)
    assert panel.path == tmp_path / "dal.cfamusic"

    panel.label.setText("első")
    panel.tempo.setValue(96)
    panel.lyrics.setPlainText("Árvíztűrő sor")
    panel.save_version()
    wait(app, panel)
    midi = tmp_path / "tema.mid"
    midi.write_bytes(b"MThd test")
    panel.import_file(midi)
    wait(app, panel)

    again = MusicPanel(host)
    again.open_project(tmp_path / "dal.cfamusic")
    wait(app, again)
    assert (again.label.text(), again.tempo.value(), again.lyrics.toPlainText()) == ("első", 96, "Árvíztűrő sor")
    again.assets.setCurrentRow(0)
    again.export_file(tmp_path / "out.mid")
    wait(app, again)
    assert (tmp_path / "out.mid").read_bytes() == b"MThd test"
    assert not host.errors


def test_imported_audio_is_exported_as_flac(app: QApplication, tmp_path: Path) -> None:
    host = Host()
    panel = MusicPanel(host)
    panel.create_project(tmp_path / "felvétel", "Felvétel", "imported_recording")
    wait(app, panel)
    source = tmp_path / "take.wav"
    with wave.open(str(source), "wb") as file:
        file.setnchannels(1)
        file.setsampwidth(2)
        file.setframerate(8000)
        file.writeframes(b"\x00\x40" * 100)
    panel.import_file(source)
    wait(app, panel)
    panel.assets.setCurrentRow(0)
    panel.export_file(tmp_path / "out.flac", "flac")
    wait(app, panel)
    assert (tmp_path / "out.flac").read_bytes()[:4] == b"fLaC"
    assert not host.errors


def test_mp3_is_converted_by_the_engine_from_a_temporary_wav(app: QApplication, tmp_path: Path) -> None:
    calls: list[tuple[str, dict[str, Any], bytes]] = []

    class Engine:
        fail = ""

        def execute(
            self,
            command: str,
            params: dict[str, Any],
            on_reply: Callable[..., None],
            on_error: Callable[[str], None],
        ) -> None:
            calls.append((command, params, Path(params["input"]).read_bytes()[:4]))
            on_error(self.fail) if self.fail else on_reply({}, None)

    class Mp3Host(Host):
        engine = Engine()

    host = Mp3Host()
    panel = MusicPanel(host)
    panel.create_project(tmp_path / "dal", "Dal", "imported_recording")
    wait(app, panel)
    source = tmp_path / "take.wav"
    with wave.open(str(source), "wb") as file:
        file.setnchannels(1)
        file.setsampwidth(2)
        file.setframerate(8000)
        file.writeframes(b"\x00\x40" * 100)
    panel.import_file(source)
    wait(app, panel)
    panel.assets.setCurrentRow(0)
    panel.export_file(tmp_path / "out.mp3", "mp3")
    wait(app, panel)
    command, params, head = calls[-1]
    assert (command, head) == ("audio.atracConvert", b"RIFF")
    assert (params["output"], params["format"]) == (str((tmp_path / "out.mp3").resolve()), "mp3")
    assert not Path(params["input"]).exists()
    assert not host.errors

    Engine.fail = "MP3 needs the FFmpeg backend with libmp3lame"
    panel.assets.setCurrentRow(0)
    panel.export_file(tmp_path / "out.mp3", "mp3")
    wait(app, panel)
    assert host.errors[-1] == Engine.fail


def test_the_loudness_of_imported_audio_is_logged(app: QApplication, tmp_path: Path) -> None:
    host = Host()
    panel = MusicPanel(host)
    panel.create_project(tmp_path / "hang", "Hang", "vocal_song")
    wait(app, panel)
    source = tmp_path / "csend.wav"
    with wave.open(str(source), "wb") as out:
        out.setnchannels(2)
        out.setsampwidth(2)
        out.setframerate(48_000)
        out.writeframes(bytes(4 * 48_000))
    panel.import_file(source)
    wait(app, panel)
    panel.assets.setCurrentRow(0)
    assert panel.loudness_button.isEnabled()
    panel.check_loudness()
    wait(app, panel)
    assert host.errors and "LUFS" in host.errors[-1] and "csend.wav" in host.errors[-1]


def test_a_refused_file_is_reported_and_nothing_opens(app: QApplication, tmp_path: Path) -> None:
    host = Host()
    panel = MusicPanel(host)
    bad = tmp_path / "bad.cfamusic"
    bad.write_bytes(b"not a package")
    panel.open_project(bad)
    wait(app, panel)
    assert panel.path is None and host.errors


def test_generated_music_becomes_a_new_version(
    app: QApplication, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    generator = program.locate(program.GENERATE)
    if generator is None or program.locate(program.WORKER) is None:
        pytest.skip("cfa4-music-generate and the audio worker are not built")
    mock = tmp_path / "mock-generate"
    mock.write_text(f'#!/bin/sh\nexec "{generator}" --mock "$@"\n')
    mock.chmod(0o755)
    monkeypatch.setenv("CFA4_MUSIC_GENERATE", str(mock))
    host = Host()
    panel = MusicPanel(host)
    panel.create_project(tmp_path / "uj", "Új", "instrumental")
    wait(app, panel)
    panel.generate("nyugodt vonósok", 5, str(tmp_path), str(tmp_path / "libaudiocpp.so"))
    wait(app, panel)
    assert panel.label.text() == "AI" and panel.assets.count() == 1
    assert panel.assets.item(0).text() == "generated-1.wav"


class Dock:
    shown = False

    def show(self) -> None:
        self.shown = True

    def raise_(self) -> None:
        pass


def test_composing_starts_from_an_audio_track(app: QApplication, monkeypatch: pytest.MonkeyPatch) -> None:
    asked: list[bool] = []
    monkeypatch.setattr(MusicPanel, "new_project", lambda self: asked.append(True))
    dock = Dock()
    items: dict[str, Callable[[int], None]] = {}

    class TrackHost(Host):
        def add_panel(self, title: str, widget: object) -> Dock:
            return dock

        def add_menu_action(self, *args: object, **kwargs: object) -> None:
            pass

        def add_audio_track_action(self, name: str, label: str, callback: Callable[[int], None]) -> None:
            items[name] = callback

    register(TrackHost())
    items["studio.music.fromTrack"](7)
    assert dock.shown and asked == [True]


def test_a_stem_is_kept_apart_and_exported_on_its_own(app: QApplication, tmp_path: Path) -> None:
    host = Host()
    panel = MusicPanel(host)
    panel.create_project(tmp_path / "sav", "Sáv", "imported_recording")
    wait(app, panel)
    source = tmp_path / "dob.wav"
    source.write_bytes(b"RIFF stem")
    panel.import_file(source, "stem")
    wait(app, panel)
    assert panel.assets.item(0).toolTip() == "Stem"
    panel.assets.setCurrentRow(0)
    panel.export_file(tmp_path / "ki.wav")
    wait(app, panel)
    assert (tmp_path / "ki.wav").read_bytes() == b"RIFF stem"
    assert not host.errors
