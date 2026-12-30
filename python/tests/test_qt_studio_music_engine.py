# SPDX-License-Identifier: GPL-3.0-or-later
"""Music Studio → timeline against the editor's real engine (``cfa4-cli serve``).

Skips unless ``CFA4_CLI`` names a built engine; CI of this repository has none.
"""

from __future__ import annotations

import json
import os
import subprocess
import wave
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from cfa4_qt.studios.music.timeline import place_on_timeline

CLI = os.environ.get("CFA4_CLI", "")
pytestmark = pytest.mark.skipif(not Path(CLI).is_file(), reason="CFA4_CLI does not name an engine")


class Engine:
    """``engine.execute`` over the line protocol, one request at a time."""

    def __init__(self) -> None:
        self.process = subprocess.Popen([CLI, "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.count = 0

    def request(self, command: str, params: dict[str, Any]) -> dict[str, Any]:
        assert self.process.stdin is not None and self.process.stdout is not None
        self.count += 1
        line = {"id": self.count, "method": "engine.execute", "params": {"command": command, "params": params}}
        self.process.stdin.write(json.dumps(line) + "\n")
        self.process.stdin.flush()
        while True:
            reply: dict[str, Any] = json.loads(self.process.stdout.readline())
            if reply.get("id") == self.count:
                return reply

    def execute(
        self, command: str, params: dict[str, Any], on_reply: Callable[..., None], on_error: Callable[[str], None]
    ) -> None:
        reply = self.request(command, params)
        if "error" in reply:
            on_error(str(reply["error"]))
        else:
            on_reply(reply["result"])


class Host:
    def __init__(self, engine: Engine) -> None:
        self.engine = engine


def test_a_wav_lands_on_a_new_audio_track(tmp_path: Path) -> None:
    audio = tmp_path / "zene.wav"
    with wave.open(str(audio), "wb") as file:
        file.setnchannels(2)
        file.setsampwidth(3)
        file.setframerate(48000)
        file.writeframes(b"\x00" * 6 * 48000)
    engine = Engine()
    try:
        errors: list[str] = []
        place_on_timeline(Host(engine), audio, errors.append)
        assert errors and errors[0], "no sequence is open yet"

        new = engine.request("file.newSequence", {"name": "S", "width": 1920, "height": 1080})
        assert "error" not in new, new
        before = engine.request("sequence.inspect", {})["result"]
        errors.clear()
        place_on_timeline(Host(engine), audio, errors.append)
        assert errors == [""], errors
        after = engine.request("sequence.inspect", {})["result"]
        assert len(after["audio"]) == len(before["audio"]) + 1
        assert [item["name"] for item in after["audio"][-1]["items"]] == ["zene.wav"]
        assert not any(track["items"] for track in after["video"])
    finally:
        engine.process.kill()
        engine.process.wait()
