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


def manifest_of(source: SkillSource, origin: str | None, kind: str = "local", derived_from: list[str] | None = None) -> dict[str, Any]:
    return {
        **({"derived_from": derived_from} if derived_from else {}),
        "schema": MANIFEST_SCHEMA,
        "input_sha256": source.input_sha256,
        "name": source.frontmatter.get("name"),
        "description": source.frontmatter.get("description"),
        "license_declared": source.frontmatter.get("license"),
        "license_files": source.license_files,
        "origin": {"kind": kind, "label": origin, "path": str(source.root), "git_commit": source.git_commit},
        "imported_at": _now(),
        "total_bytes": source.total_bytes,
        "files": [
            {"path": f.path, "size": f.size, "sha256": f.sha256, "executable_in_source": f.executable}
            for f in source.files
        ],
        "excluded": source.excluded,
        "intake_notes": source.notes,
    }


def import_skill(source: SkillSource, root: Path, origin: str | None = None, kind: str = "local", derived_from: list[str] | None = None) -> tuple[Path, bool]:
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
                json.dumps(manifest_of(source, origin, kind, derived_from), indent=2, sort_keys=True, ensure_ascii=True) + "\n",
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


STATE_VALIDATED = "validated"
VALIDATIONS_FILE = "validations.jsonl"


def same_name(directory: Path) -> list[Path]:
    """The other entries of the registry whose front matter ``name`` is this one's (name only, not similarity)."""
    name = manifest(directory).get("name")
    if not isinstance(name, str) or not name:
        return []
    root = directory.parent
    return [root / row["input_sha256"] for row in list_skills(root) if row["name"] == name and row["input_sha256"] != directory.name]


def resolve_id(root: Path, ident: str) -> Path:
    """Registry directory of a full ``input_sha256`` or a unique prefix of at least 8 hex characters."""
    from .errors import SKILL_AMBIGUOUS_ID, SKILL_UNKNOWN_ID

    ident = ident.lower()
    if len(ident) < 8 or len(ident) > 64 or any(c not in "0123456789abcdef" for c in ident):
        raise SkillQaError(SKILL_UNKNOWN_ID, "not a skill directory and not an id (8-64 hex characters)")
    try:
        hits = sorted(p for p in root.iterdir() if p.is_dir() and p.name.startswith(ident))
    except OSError:
        hits = []
    if not hits:
        raise SkillQaError(SKILL_UNKNOWN_ID, "no imported skill has this id")
    if len(hits) > 1:
        raise SkillQaError(SKILL_AMBIGUOUS_ID, "the id prefix matches more than one skill")
    return hits[0]


def executable_paths(directory: Path) -> set[str]:
    """Paths that had the execute bit in the original (the registry copy never keeps the bit)."""
    try:
        manifest = json.loads((directory / "manifest.json").read_text(encoding="utf-8"))
        return {f["path"] for f in manifest["files"] if f.get("executable_in_source") is True}
    except (OSError, ValueError, KeyError, TypeError):
        return set()


def last_validation(directory: Path) -> dict[str, Any] | None:
    try:
        lines = (directory / VALIDATIONS_FILE).read_text(encoding="utf-8").splitlines()
    except OSError:
        return None
    for line in reversed(lines):
        try:
            value = json.loads(line)
        except ValueError:
            continue
        if isinstance(value, dict):
            return value
    return None


def record_validation(directory: Path, result: dict[str, Any]) -> None:
    """Append the result (append-only) and the ``validated`` state. Only full and revalidate runs are recorded."""
    line = json.dumps({**result, "at": _now()}, sort_keys=True, ensure_ascii=True) + "\n"
    try:
        fd = os.open(directory / VALIDATIONS_FILE, os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_CLOEXEC, 0o600)
        try:
            os.write(fd, line.encode("ascii"))
            os.fsync(fd)
        finally:
            os.close(fd)
        seq = len(read_states(directory)) + 1
        _append_state(directory, {"seq": seq, "state": STATE_VALIDATED, "at": _now(), "actor_kind": "os_user",
                                  "mode": result.get("mode"), "rules_version": result.get("rules_version")})
    except OSError as exc:
        raise SkillQaError(SKILL_IO_ERROR, f"cannot record the validation: {exc.strerror}") from exc


STATE_REVIEWED = "reviewed"
REVIEWS_FILE = "reviews.jsonl"
REVIEW_VERDICTS = ("APPROVE", "CAUTION", "REJECT")
MAX_NOTE_CHARS = 2000
MAX_REVIEWER_CHARS = 80


def _clean(text: str) -> str:
    return "".join(c for c in text if c == "\n" or (c.isprintable()))


def last_review(directory: Path) -> dict[str, Any] | None:
    """Newest review attestation of this exact content (``input_sha256`` is the directory name), or None."""
    try:
        lines = (directory / REVIEWS_FILE).read_text(encoding="utf-8").splitlines()
    except OSError:
        return None
    for line in reversed(lines):
        try:
            value = json.loads(line)
        except ValueError:
            continue
        if isinstance(value, dict) and value.get("input_sha256") == directory.name:
            return value
    return None


def check_review(reviewer: str, verdict: str, note: str) -> tuple[str, str]:
    """The cleaned reviewer and note, or ``SKILLQA_REVIEW_INVALID``. Writes nothing."""
    from .errors import SKILLQA_REVIEW_INVALID

    reviewer = _clean(reviewer).strip()
    note = _clean(note).strip()
    if verdict not in REVIEW_VERDICTS:
        raise SkillQaError(SKILLQA_REVIEW_INVALID, "verdict must be APPROVE, CAUTION or REJECT")
    if not reviewer or len(reviewer) > MAX_REVIEWER_CHARS:
        raise SkillQaError(SKILLQA_REVIEW_INVALID, f"reviewer is required, at most {MAX_REVIEWER_CHARS} characters")
    if not note or len(note) > MAX_NOTE_CHARS:
        raise SkillQaError(SKILLQA_REVIEW_INVALID, f"note is required, at most {MAX_NOTE_CHARS} characters")
    return reviewer, note


def record_review(directory: Path, reviewer: str, verdict: str, note: str, actor_kind: str = "os_user", acknowledged: list[str] | None = None) -> dict[str, Any]:
    """Append a review attestation (D3b, mandatory check ``review`` of the gate). Append-only, owner-only file."""
    reviewer, note = check_review(reviewer, verdict, note)
    entry = {"input_sha256": directory.name, "reviewer": reviewer, "verdict": verdict, "note": note, "at": _now(),
             "actor_kind": actor_kind, "acknowledged": acknowledged or []}
    line = json.dumps(entry, sort_keys=True, ensure_ascii=True) + "\n"
    try:
        fd = os.open(directory / REVIEWS_FILE, os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_CLOEXEC, 0o600)
        try:
            os.write(fd, line.encode("ascii"))
            os.fsync(fd)
        finally:
            os.close(fd)
        seq = len(read_states(directory)) + 1
        _append_state(directory, {"seq": seq, "state": STATE_REVIEWED, "at": entry["at"], "actor_kind": actor_kind,
                                  "verdict": verdict})
    except OSError as exc:
        raise SkillQaError(SKILL_IO_ERROR, f"cannot record the review: {exc.strerror}") from exc
    return entry


SCANS_FILE = "scans.jsonl"


def _append_line(path: Path, entry: dict[str, Any]) -> None:
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_APPEND | os.O_CLOEXEC, 0o600)
    try:
        os.write(fd, (json.dumps(entry, sort_keys=True, ensure_ascii=True) + "\n").encode("ascii"))
        os.fsync(fd)
    finally:
        os.close(fd)


def _last_line(path: Path) -> dict[str, Any] | None:
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError:
        return None
    for line in reversed(lines):
        try:
            value = json.loads(line)
        except ValueError:
            continue
        if isinstance(value, dict):
            return value
    return None


def record_scan(directory: Path, scan: dict[str, Any]) -> None:
    """Append a scan result (needed by the gate; ``scan --record``). Append-only, owner-only."""
    try:
        _append_line(directory / SCANS_FILE, {**scan, "input_sha256": directory.name, "at": _now()})
    except OSError as exc:
        raise SkillQaError(SKILL_IO_ERROR, f"cannot record the scan: {exc.strerror}") from exc


def last_scan(directory: Path) -> dict[str, Any] | None:
    return _last_line(directory / SCANS_FILE)


def append_lifecycle(directory: Path, state: str, **fields: Any) -> dict[str, Any]:
    """Append a lifecycle state entry (D4b). The caller has already checked the transition and audited it."""
    entry = {"seq": len(read_states(directory)) + 1, "state": state, "at": _now(), **fields}
    try:
        _append_state(directory, entry)
    except OSError as exc:
        raise SkillQaError(SKILL_IO_ERROR, f"cannot record the state: {exc.strerror}") from exc
    return entry


def manifest(directory: Path) -> dict[str, Any]:
    try:
        value = json.loads((directory / "manifest.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return value if isinstance(value, dict) else {}


TOMBSTONES = ".deleted"


def delete_skill(root: Path, directory: Path, actor_kind: str, previous_state: str, reason: str | None) -> Path:
    """Remove a skill's whole registry entry and leave a content-free tombstone (GDPR erasure, plan 15.5).

    The tombstone keeps only the hash, the time, the actor kind and the previous state: no name, no content, no report.
    The directory must be a real (non-symlink) child of ``root``; the tombstone is written before the removal, so an
    interrupted removal is finished by running the verb again.
    """
    if directory.is_symlink() or not directory.is_dir() or directory.resolve().parent != root.resolve():
        raise SkillQaError(SKILL_IO_ERROR, "the registry entry is not a plain directory of the registry")
    tomb_dir = root / TOMBSTONES
    entry = {"actor_kind": actor_kind, "deleted_at": _now(), "input_sha256": directory.name, "previous_state": previous_state}
    if reason:
        entry["reason"] = reason
    try:
        tomb_dir.mkdir(mode=0o700, exist_ok=True)
        _append_line(tomb_dir / "tombstones.jsonl", entry)
        shutil.rmtree(directory)
    except OSError as exc:
        raise SkillQaError(SKILL_IO_ERROR, f"cannot delete the skill completely ({exc.strerror}); run the verb again") from exc
    return directory
