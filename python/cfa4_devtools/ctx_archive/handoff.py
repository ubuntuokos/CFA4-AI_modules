# SPDX-License-Identifier: GPL-3.0-or-later
"""T2 handoff block (plan G3, CM6): the durable resume summary kept in the PR, at most 2 KiB.

The block never replaces the archive or the PR; it points at them. It is validated, secret-redacted and bounded
without silent cuts: an oversize block is an error that names what to shorten (details belong in links).
"""
from __future__ import annotations

import re
from dataclasses import dataclass, field

from .redact import redact

MAX_BLOCK_BYTES = 2048
MARK_OPEN = "<!-- cfa4-handoff:v1 -->"
MARK_CLOSE = "<!-- /cfa4-handoff -->"
_LISTS = ("done", "open_issues", "files", "decisions", "failed", "links")
_TITLES = {
    "done": "Kész", "open_issues": "Nyitott", "files": "Fájlok", "decisions": "Döntések",
    "failed": "Sikertelen", "links": "Hivatkozások",
}


class HandoffError(ValueError):
    """The block is incomplete or over the size limit (never silently cut)."""


@dataclass
class Handoff:
    task_id: str
    project: str
    goal: str
    next_step: str
    last_validation: str
    done: list[str] = field(default_factory=list)
    open_issues: list[str] = field(default_factory=list)
    files: list[str] = field(default_factory=list)
    decisions: list[str] = field(default_factory=list)
    failed: list[str] = field(default_factory=list)
    links: list[str] = field(default_factory=list)


def _line(value: str) -> str:
    return " ".join(value.split())


def render(h: Handoff) -> str:
    """Validate, redact and render. Raises HandoffError on a missing mandatory field or over MAX_BLOCK_BYTES."""
    problems = [n for n in ("task_id", "project", "goal", "next_step", "last_validation") if not _line(getattr(h, n))]
    if not h.links:
        problems.append("links")  # durable references (PR, branch, issue, CI run) are mandatory
    if problems:
        raise HandoffError("missing mandatory field(s): " + ", ".join(problems))
    lines = [MARK_OPEN, f"**Átadási blokk** · {_line(h.task_id)} · {_line(h.project)}",
             f"- Cél: {_line(h.goal)}", f"- Következő lépés: {_line(h.next_step)}",
             f"- Utolsó validáció: {_line(h.last_validation)}"]
    for name in _LISTS:
        items = [_line(i) for i in getattr(h, name) if _line(i)]
        if items:
            lines.append(f"- {_TITLES[name]}:")
            lines.extend(f"  - {i}" for i in items)
    lines.append(MARK_CLOSE)
    text, _ = redact("\n".join(lines))
    size = len(text.encode("utf-8"))
    if size > MAX_BLOCK_BYTES:
        raise HandoffError(f"block is {size} bytes, limit {MAX_BLOCK_BYTES}: move detail into links, nothing was cut")
    return text


def extract(text: str) -> str | None:
    """The handoff block inside a PR description or comment, or None."""
    m = re.search(re.escape(MARK_OPEN) + r".*?" + re.escape(MARK_CLOSE), text, re.S)
    return m.group(0) if m else None


def check(block: str) -> list[str]:
    """Return a list of problems (empty = valid) for an existing block."""
    problems: list[str] = []
    if not (block.startswith(MARK_OPEN) and block.rstrip().endswith(MARK_CLOSE)):
        problems.append("missing markers")
    if len(block.encode("utf-8")) > MAX_BLOCK_BYTES:
        problems.append(f"over {MAX_BLOCK_BYTES} bytes")
    for label in ("- Cél:", "- Következő lépés:", "- Utolsó validáció:", "- Hivatkozások:"):
        if label not in block:
            problems.append(f"missing {label}")
    if redact(block)[1]:
        problems.append("contains a secret-like value")
    return problems
