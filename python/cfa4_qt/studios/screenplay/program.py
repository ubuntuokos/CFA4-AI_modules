# SPDX-License-Identifier: GPL-3.0-or-later
"""Runs ``cfa4-screenplay`` (``crates/screenplay``) without blocking the window."""

from __future__ import annotations

import json
import os
import shutil
from collections.abc import Callable
from pathlib import Path
from typing import Any

import shiboken6
from PySide6.QtCore import QObject, QProcess, QTimer

from ...i18n import tr

NAME = "cfa4-screenplay"
TIMEOUT_MS = 30_000

Success = Callable[[dict[str, Any]], None]
# code (USAGE, INVALID, LIMIT, FIDELITY, or PROGRAM for this side), message, losses
Failure = Callable[[str, str, list[dict[str, str]]], None]


def locate() -> Path | None:
    """``$CFA4_SCREENPLAY``, else the checkout's build, else ``PATH``; nothing is downloaded."""
    chosen = os.environ.get("CFA4_SCREENPLAY")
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


def _parse(output: bytes) -> dict[str, Any]:
    reply = json.loads(output)
    if not isinstance(reply, dict):
        raise ValueError("not a JSON object")
    return reply


def run(parent: QObject, args: list[str], stdin: str, on_reply: Success, on_error: Failure) -> None:
    """One program run; exactly one of the callbacks is called, later
    (none if ``parent`` is destroyed first)."""
    program = locate()
    if program is None:
        on_error("PROGRAM", tr("The screenplay program (cfa4-screenplay) is not installed."), [])
        return
    process = QProcess(parent)
    done = False

    def finish(*_ignored: object) -> None:
        nonlocal done
        if done or not shiboken6.isValid(process):  # the panel was closed meanwhile
            return
        done = True
        process.deleteLater()
        try:
            reply = _parse(bytes(process.readAllStandardOutput().data()))
        except ValueError:
            detail = process.errorString()
            on_error("PROGRAM", tr("The screenplay program failed: {error}").replace("{error}", detail), [])
            return
        if reply.get("ok") is True:
            on_reply(reply)
            return
        error = reply.get("error")
        error = error if isinstance(error, dict) else {}
        on_error(str(error.get("code", "PROGRAM")), str(error.get("message", "")), list(error.get("losses") or []))

    def failed(error: QProcess.ProcessError) -> None:
        if error == QProcess.ProcessError.FailedToStart:  # no `finished` follows
            finish()

    process.finished.connect(finish)
    process.errorOccurred.connect(failed)
    QTimer.singleShot(TIMEOUT_MS, process, process.kill)
    process.start(str(program), args)
    process.write(stdin.encode("utf-8"))
    process.closeWriteChannel()
