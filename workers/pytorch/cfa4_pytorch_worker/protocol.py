# SPDX-License-Identifier: GPL-3.0-or-later
"""JSON-lines helpers of worker protocol v1 (mirror of crates/ai-workers). Strict, bounded."""

from __future__ import annotations

import json
from typing import Any, BinaryIO, TextIO

from . import PROTOCOL

MAX_LINE = 1024 * 1024

# FailureKind values of cfa4-ai-jobs (snake_case on the wire).
WORKER_CRASH = "worker_crash"
OUT_OF_MEMORY = "out_of_memory"
MODEL_INTEGRITY = "model_integrity"
LICENSE_MISSING = "license_missing"
INVALID_REQUEST = "invalid_request"


class RunError(Exception):
    def __init__(self, kind: str, message: str) -> None:
        super().__init__(message)
        self.kind = kind
        self.message = message


def send(out: TextIO, msg: dict[str, Any]) -> None:
    line = json.dumps(msg, separators=(",", ":"), allow_nan=False)
    out.write(line + "\n")
    out.flush()


def ready() -> dict[str, Any]:
    return {"type": "ready", "protocol": PROTOCOL}


def error(kind: str, message: str) -> dict[str, Any]:
    return {"type": "error", "kind": kind, "message": message[:2000]}


def read_message(inp: BinaryIO) -> dict[str, Any] | None:
    """One bounded line; None at EOF. Raises RunError(invalid_request) on a bad line."""
    raw = inp.readline(MAX_LINE + 1)
    if not raw:
        return None
    if len(raw) > MAX_LINE:
        raise RunError(INVALID_REQUEST, "line too long")
    try:
        msg = json.loads(raw.decode("utf-8"), parse_constant=_no_constant)
    except (UnicodeDecodeError, ValueError) as exc:
        raise RunError(INVALID_REQUEST, f"not a JSON line: {exc}") from exc
    if not isinstance(msg, dict) or not isinstance(msg.get("type"), str):
        raise RunError(INVALID_REQUEST, "line is not a message object")
    return msg


def _no_constant(name: str) -> Any:
    raise ValueError(f"{name} is not allowed")
