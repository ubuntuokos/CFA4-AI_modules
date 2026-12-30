# SPDX-License-Identifier: GPL-3.0-or-later
"""Runs ``cfa4-music-compose`` (``crates/music-compose``) without blocking the window."""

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

Success = Callable[[dict[str, Any]], None]
Failure = Callable[[str], None]


def locate() -> Path | None:
    """``$CFA4_MUSIC_COMPOSE``, else the checkout's build, else ``PATH``; nothing is downloaded."""
    chosen = os.environ.get("CFA4_MUSIC_COMPOSE")
    if chosen:
        return Path(chosen).expanduser()
    parents = Path(__file__).resolve().parents
    if len(parents) > 4:
        for build in ("target/release", "target/debug"):
            candidate = parents[4] / build / NAME
            if candidate.is_file():
                return candidate
    found = shutil.which(NAME)
    return Path(found) if found else None


def run(parent: QObject, args: list[str], stdin: str, on_reply: Success, on_error: Failure) -> None:
    """One program run; exactly one of the callbacks is called, later (none if ``parent`` is
    destroyed first). No timeout: a large asset may take long to copy, and the package is only
    replaced once the new one is complete."""
    program = locate()
    if program is None:
        on_error(tr("The music program (cfa4-music-compose) is not installed."))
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
