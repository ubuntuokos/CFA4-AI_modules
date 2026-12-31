# SPDX-License-Identifier: GPL-3.0-or-later
"""Runs the Music Studio programs (``cfa4-music-compose``, ``cfa4-music-generate``) without
blocking the window."""

from __future__ import annotations

import json
import os
import shutil
from collections.abc import Callable
from pathlib import Path
from typing import Any

import shiboken6
from PySide6.QtCore import QObject, QProcess

from ...i18n import tr

NAME = "cfa4-music-compose"
GENERATE = "cfa4-music-generate"
WORKER = "cfa4-audio-runtime-worker"
_ENV = {NAME: "CFA4_MUSIC_COMPOSE", GENERATE: "CFA4_MUSIC_GENERATE", WORKER: "CFA4_AUDIO_WORKER"}

Success = Callable[[dict[str, Any]], None]
Failure = Callable[[str], None]


def locate(name: str = NAME) -> Path | None:
    """The program's environment variable (``$CFA4_MUSIC_COMPOSE``, …), else the checkout's build, else ``PATH``; nothing is downloaded."""
    chosen = os.environ.get(_ENV[name])
    if chosen:
        return Path(chosen).expanduser()
    parents = Path(__file__).resolve().parents
    if len(parents) > 4:
        for build in ("target/release", "target/debug"):
            candidate = parents[4] / build / name
            if candidate.is_file():
                return candidate
    found = shutil.which(name)
    return Path(found) if found else None


def run(parent: QObject, args: list[str], stdin: str, on_reply: Success, on_error: Failure, name: str = NAME) -> None:
    """One program run; exactly one of the callbacks is called, later (none if ``parent`` is
    destroyed first). No timeout: a large asset may take long to copy, and the package is only
    replaced once the new one is complete."""
    program = locate(name)
    if program is None:
        on_error(f"{tr('The music program is not installed:')} {name}")
        return
    process = QProcess(parent)
    done = False

    def finish(*_ignored: object) -> None:
        nonlocal done
        if done or not shiboken6.isValid(process):  # the panel was closed meanwhile
            return
        done = True
        output = bytes(process.readAllStandardOutput().data())
        process.deleteLater()
        try:
            reply = json.loads(output)
            project = reply["project"] if reply["ok"] else None
            message = "" if reply["ok"] else str(reply["error"]["message"])
        except (ValueError, KeyError, TypeError):
            on_error(tr("The music program did not answer."))
            return
        if isinstance(project, dict):
            if "loudness" in reply:  # asked for by `loudness` only
                project = {**project, "loudness": reply["loudness"]}
            on_reply(project)
        else:
            on_error(message)

    def failed(error: QProcess.ProcessError) -> None:
        if error == QProcess.ProcessError.FailedToStart:  # no `finished` follows
            finish()

    process.finished.connect(finish)
    process.errorOccurred.connect(failed)
    process.start(str(program), args)
    process.write(stdin.encode("utf-8"))
    process.closeWriteChannel()
