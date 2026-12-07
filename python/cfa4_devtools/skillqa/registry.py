# SPDX-License-Identifier: GPL-3.0-or-later
"""File-based skill registry (D1). Content-addressed, never executable, state changes append-only.

Layout (the D->P contract proposal, 2026-11-28)::

    <root>/<input_sha256>/manifest.json     what was imported, provenance, notes
    <root>/<input_sha256>/source/...        untouched copy, files 0600, directories 0700 (owner only, no execute bit on files)
    <root>/<input_sha256>/state.jsonl       append-only state log, one JSON object per line

``state.jsonl`` replaces the proposed ``state.json``: a JSON array cannot be appended to without
rewriting it, and an append-only log is what the plan requires.
"""
from __future__ import annotations

import json
import os
import shutil
import tempfile
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from .errors import SKILL_IO_ERROR, SkillQaError
from .intake import SkillSource

MANIFEST_SCHEMA = "cfa4.skillqa.manifest/1"
STATE_IMPORTED = "imported"


def default_root() -> Path:
    override = os.environ.get("CFA4_SKILLS_HOME")
    if override:
        return Path(override)
    data_home = os.environ.get("XDG_DATA_HOME") or os.path.join(os.path.expanduser("~"), ".local", "share")
    return Path(data_home) / "cfa4" / "skills"


def _now() -> str:
    return datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


def _append_state(directory: Path, entry: dict[str, Any]) -> None:
    line = json.dumps(entry, sort_keys=True, ensure_ascii=True) + "\n"
    fd = os.open(directory / "state.jsonl", os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_CLOEXEC, 0o600)
    try:
        os.write(fd, line.encode("ascii"))
        os.fsync(fd)
    finally:
        os.close(fd)


def read_states(directory: Path) -> list[dict[str, Any]]:
    states: list[dict[str, Any]] = []
    try:
        text = (directory / "state.jsonl").read_text(encoding="utf-8")
    except OSError:
        return states
    for line in text.splitlines():
        try:
            value = json.loads(line)
        except ValueError:
            continue
        if isinstance(value, dict):
            states.append(value)
    return states


def manifest_of(source: SkillSource, origin: str | None) -> dict[str, Any]:
    return {
        "schema": MANIFEST_SCHEMA,
        "input_sha256": source.input_sha256,
        "name": source.frontmatter.get("name"),
        "description": source.frontmatter.get("description"),
        "license_declared": source.frontmatter.get("license"),
        "license_files": source.license_files,
        "origin": {"kind": "local", "label": origin, "path": str(source.root), "git_commit": source.git_commit},
        "imported_at": _now(),
        "total_bytes": source.total_bytes,
        "files": [
            {"path": f.path, "size": f.size, "sha256": f.sha256, "executable_in_source": f.executable}
            for f in source.files
        ],
        "excluded": source.excluded,
        "intake_notes": source.notes,
    }


def import_skill(source: SkillSource, root: Path, origin: str | None = None) -> tuple[Path, bool]:
    """Store ``source``; return (directory, already_present). Idempotent: the same content is stored once."""
    target = root / source.input_sha256
    try:
        root.mkdir(mode=0o700, parents=True, exist_ok=True)
        if target.is_dir():
            return target, True
        staging = Path(tempfile.mkdtemp(prefix=".import-", dir=root))
        try:
            for rel, data in source.contents.items():
                dest = staging / "source" / rel
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(data)
                dest.chmod(0o600)
            for directory in [staging / "source", *(staging / "source").rglob("*")]:
                if directory.is_dir():
                    directory.chmod(0o700)
            (staging / "manifest.json").write_text(
                json.dumps(manifest_of(source, origin), indent=2, sort_keys=True, ensure_ascii=True) + "\n",
                encoding="ascii",
            )
            (staging / "manifest.json").chmod(0o600)
            _append_state(staging, {"seq": 1, "state": STATE_IMPORTED, "at": _now(), "actor_kind": "os_user"})
            os.rename(staging, target)
        except BaseException:
            shutil.rmtree(staging, ignore_errors=True)
            raise
    except OSError as exc:
        if target.is_dir():  # lost a race with a parallel import of the same content
            return target, True
        raise SkillQaError(SKILL_IO_ERROR, f"cannot store the skill: {exc.strerror}") from exc
    return target, False


def list_skills(root: Path) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    try:
        names = sorted(p for p in root.iterdir() if p.is_dir() and not p.name.startswith("."))
    except OSError:
        return rows
    for directory in names:
        try:
            manifest = json.loads((directory / "manifest.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if not isinstance(manifest, dict):
            continue
        states = read_states(directory)
        rows.append(
            {
                "input_sha256": directory.name,
                "name": manifest.get("name"),
                "state": states[-1].get("state") if states else None,
                "imported_at": manifest.get("imported_at"),
            }
        )
    return rows
