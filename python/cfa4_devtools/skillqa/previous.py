# SPDX-License-Identifier: GPL-3.0-or-later
"""The update gate (SM-2, CFA4-SKILLS-PLAN-001 13.5): what differs from the version of the same name.

Everything named here comes from a skill and is hostile text: control characters are replaced, lengths and counts are
bounded. Only the name relates two entries; similarity is a different item (S3-6).
"""
from __future__ import annotations

import re
from pathlib import Path
from typing import Any

from . import lifecycle, registry
from .frontmatter import parse_frontmatter

MAX_ITEMS = 500
MAX_TEXT = 300
MAX_SKILL_MD = 1_000_000
_CONTROL = re.compile(r"[\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]")
# one tool, with its optional argument pattern: ``Read``, ``Bash(git add:*)``
_TOOL = re.compile(r"[^\s,()]+(?:\([^)]*\))?")


def _clean(values: Any) -> list[str]:
    return [_CONTROL.sub("?", str(v))[:MAX_TEXT] for v in sorted(values)[:MAX_ITEMS]]


def _files(directory: Path) -> dict[str, str]:
    files = registry.manifest(directory).get("files")
    return {str(f.get("path")): str(f.get("sha256")) for f in files if isinstance(f, dict)} if isinstance(files, list) else {}


def _tools(directory: Path) -> set[str]:
    try:
        with open(directory / "source" / "SKILL.md", encoding="utf-8", errors="replace") as fh:
            declared = parse_frontmatter(fh.read(MAX_SKILL_MD)).values.get("allowed-tools")
    except OSError:
        return set()
    if declared is None:
        return set()
    return set(_TOOL.findall(declared if isinstance(declared, str) else " ".join(declared)))


def _findings(directory: Path) -> set[tuple[str, str, str]]:
    return {(str(f.get("id")), str(f.get("severity")), str(f.get("file") or "")) for f in lifecycle.gather(directory).findings}


def _finding_rows(rows: set[tuple[str, str, str]]) -> list[dict[str, str]]:
    return [dict(zip(("id", "severity", "file"), _clean_row(r), strict=True)) for r in sorted(rows)[:MAX_ITEMS]]


def _clean_row(row: tuple[str, str, str]) -> list[str]:
    return [_CONTROL.sub("?", v)[:MAX_TEXT] for v in row]


def previous_of(directory: Path) -> Path | None:
    """The version an approver compares against: the active one of the same name, else the newest imported before."""
    others = registry.same_name(directory)
    active = [d for d in others if lifecycle.current_state(d) == "active"]
    mine = str(registry.manifest(directory).get("imported_at") or "")
    earlier = [d for d in others if str(registry.manifest(d).get("imported_at") or "") <= mine]
    pool = active or earlier
    return max(pool, key=lambda d: (str(registry.manifest(d).get("imported_at") or ""), d.name)) if pool else None


def compare(directory: Path) -> dict[str, Any] | None:
    """The report's ``previous`` block, or ``None`` when no other version of this name is known."""
    old = previous_of(directory)
    if old is None:
        return None
    new_files, old_files = _files(directory), _files(old)
    new_tools, old_tools = _tools(directory), _tools(old)
    new_findings, old_findings = _findings(directory), _findings(old)
    return {
        "input_sha256": old.name,
        "state": lifecycle.current_state(old),
        "origin": registry.manifest(old).get("origin"),
        "files": {
            "added": _clean(new_files.keys() - old_files.keys()),
            "removed": _clean(old_files.keys() - new_files.keys()),
            "modified": _clean(p for p in new_files.keys() & old_files.keys() if new_files[p] != old_files[p]),
        },
        "allowed_tools": {"added": _clean(new_tools - old_tools), "removed": _clean(old_tools - new_tools)},
        "new_executables": _clean(registry.executable_paths(directory) - registry.executable_paths(old)),
        "findings": {"new": _finding_rows(new_findings - old_findings), "gone": _finding_rows(old_findings - new_findings)},
    }
