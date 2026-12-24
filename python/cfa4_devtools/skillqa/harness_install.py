# SPDX-License-Identifier: GPL-3.0-or-later
"""Install a checked skill into a harness skill folder (SKILLEVALUATOR P4b; plan chapter 23).

Verbs ``skill.harness.install`` / ``skill.harness.uninstall`` (plan 23.2). Rules, all fail-closed:

1. dry run is the default; nothing is written without ``dry_run=False`` *and* ``confirm=True``;
2. only a skill that passed the gate (last gate PASS or WARN, state ``approved`` or ``active``, no override,
   never quarantined or blocked) is installed;
3. only a harness the profile can say something about (``claude-code``) is a target; ``NOT_TESTED`` and
   ``UNSUPPORTED`` harnesses are refused;
4. an existing skill of the same name is never overwritten without ``overwrite=True``;
5. the target stays under the allowed root (``~/.claude/skills`` or ``<project>/.claude/skills``): no ``..``, no
   symbolic link on the way, no separator in the name;
6. the registry copy is hashed again before copying (and the written copy after it); a difference stops the install;
7. every install, uninstall and dry run is audited first and a copy is logged in ``installs.jsonl``; only a
   logged, unchanged install is removed.

The copy is made from the bytes of the registry copy (never from the original path), as private plain files (0600, folders 0700) without the
executable bit. Nothing of the skill is run. ``human_only`` (R5.12) is attached when the editor-side mechanism
(ADR 0017) exists; until then the engine command is the only caller and also needs ``confirm``.
"""
from __future__ import annotations

import json
import os
import re
import shutil
import tempfile
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from . import registry
from .audit import AuditSink
from .errors import (
    INSTALL_EXISTS,
    INSTALL_HASH_MISMATCH,
    INSTALL_NOT_APPROVED,
    INSTALL_PATH_ESCAPE,
    INSTALL_TARGET_UNSUPPORTED,
    SKILL_CONFIRM_REQUIRED,
    SKILL_IO_ERROR,
    UNINSTALL_NOT_OURS,
    SkillQaError,
)
from .harness import LOADABLE, status_of
from .intake import read_skill

INSTALLS_FILE = "installs.jsonl"
SCOPES = ("user", "project")
SAFE_NAME = re.compile(r"^[a-z0-9][a-z0-9._-]{0,63}$")
PASSING_GATES = ("PASS", "WARN")
INSTALLABLE_STATES = ("approved", "active")
LAST_BACKUP = ".cfa4-old-"
TEMP_PREFIX = ".cfa4-install-"


#: English source of the `skills.install` texts (plan 14.7); the catalogs translate them, the panel falls back to these.
INSTALL_TEXTS: dict[str, str] = {
    "install.dry_run": "Dry run: would install the skill {name} into {target} ({count} files, {bytes} bytes). Nothing was written.",
    "install.dry_run_replace": "Dry run: a skill already exists at {target}; it is replaced only on explicit request.",
    "install.confirm": "Install the skill {name} into {target}?",
    "install.done": "Installed the skill {name} into {target}.",
    "uninstall.dry_run": "Dry run: would remove the skill {name} from {target}. Nothing was written.",
    "uninstall.confirm": "Remove the skill {name} from {target}?",
    "uninstall.done": "Removed the skill {name} from {target}.",
}


def _fail(code: str, detail: str) -> SkillQaError:
    return SkillQaError(code, detail)


def _now() -> str:
    return datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


def _check_approved(directory: Path) -> None:
    states = registry.read_states(directory)
    lifecycle_states = [e for e in states if e.get("state") in ("approved", "review", "blocked", "quarantined", "active", "disabled", "released")]
    if not lifecycle_states or lifecycle_states[-1].get("state") not in INSTALLABLE_STATES:
        raise _fail(INSTALL_NOT_APPROVED, "the skill has not passed the gate (state is not approved or active)")
    gate = next((e for e in reversed(states) if "gate" in e), None)
    if gate is None or gate.get("gate") not in PASSING_GATES or any("override_reason" in e for e in states):
        raise _fail(INSTALL_NOT_APPROVED, "the last gate is not PASS or WARN, or the skill was activated by override")


def target_root(harness: str, scope: str, project_dir: str | None, home: Path | None = None) -> Path:
    """The allowed skill folder; refuses harnesses without a tested path (profile P4)."""
    if status_of(harness, True) != LOADABLE or harness != "claude-code":
        raise _fail(INSTALL_TARGET_UNSUPPORTED, f"harness {harness} has no tested install path")
    if scope not in SCOPES:
        raise _fail(INSTALL_TARGET_UNSUPPORTED, f"scope must be one of {', '.join(SCOPES)}")
    if scope == "user":
        base = home if home is not None else Path(os.path.expanduser("~"))
    else:
        if not project_dir:
            raise _fail(INSTALL_TARGET_UNSUPPORTED, "scope project needs project_dir")
        base = Path(project_dir)
        if not base.is_absolute() or ".." in base.parts or not base.is_dir():
            raise _fail(INSTALL_PATH_ESCAPE, "project_dir must be an absolute existing directory without ..")
    return base / ".claude" / "skills"


def _safe_destination(root: Path, name: str) -> Path:
    if not SAFE_NAME.match(name) or ".." in name:
        raise _fail(INSTALL_PATH_ESCAPE, "the skill name is not a safe folder name")
    # no link on the way: the parts that exist must be real directories
    current = Path(root.anchor)
    for part in root.parts[1:]:
        current = current / part
        if current.is_symlink():
            raise _fail(INSTALL_PATH_ESCAPE, "a symbolic link lies on the way to the target")
    dest = root / name
    if dest.is_symlink():
        raise _fail(INSTALL_PATH_ESCAPE, "the target is a symbolic link")
    if dest.resolve().parent != root.resolve():
        raise _fail(INSTALL_PATH_ESCAPE, "the target leaves the allowed folder")
    return dest


def _verified_source(directory: Path) -> Any:
    source = read_skill(directory / "source")
    if source.input_sha256 != directory.name:
        raise _fail(INSTALL_HASH_MISMATCH, "the registry copy no longer matches its hash")
    name = source.frontmatter.get("name", "")
    return source, name


def _installs(directory: Path) -> list[dict[str, Any]]:
    path = directory / INSTALLS_FILE
    out: list[dict[str, Any]] = []
    try:
        for line in path.read_text(encoding="utf-8").splitlines():
            try:
                value = json.loads(line)
            except ValueError:
                continue
            if isinstance(value, dict):
                out.append(value)
    except OSError:
        pass
    return out


def _log(directory: Path, entry: dict[str, Any]) -> None:
    try:
        with open(directory / INSTALLS_FILE, "a", encoding="utf-8") as fh:
            fh.write(json.dumps(entry, sort_keys=True) + "\n")
    except OSError as exc:
        raise _fail(SKILL_IO_ERROR, f"cannot log the install: {exc.strerror}") from exc


def _write_tree(dest_dir: Path, contents: dict[str, bytes]) -> None:
    for rel, data in contents.items():
        parts = Path(rel).parts
        if Path(rel).is_absolute() or ".." in parts or not parts:
            raise _fail(INSTALL_PATH_ESCAPE, "a file path of the skill leaves its folder")
        target = dest_dir.joinpath(*parts)
        target.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        fd = os.open(target, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "wb") as fh:
            fh.write(data)


def _plan(directory: Path, harness: str, scope: str, project_dir: str | None, home: Path | None, overwrite: bool) -> tuple[dict[str, Any], Any, Path, Path]:
    _check_approved(directory)
    root = target_root(harness, scope, project_dir, home)
    source, name = _verified_source(directory)
    dest = _safe_destination(root, name)
    exists = dest.exists()
    if exists and not overwrite:
        raise _fail(INSTALL_EXISTS, "a skill of this name is already installed (overwrite is off)")
    return {
        "input_sha256": directory.name,
        "name": name,
        "harness": harness,
        "scope": scope,
        "target": str(dest),
        "files": sorted(source.contents),
        "total_bytes": source.total_bytes,
        "would_overwrite": exists,
    }, source, root, dest


def install(
    directory: Path,
    sink: AuditSink,
    actor: str,
    *,
    harness: str = "claude-code",
    scope: str = "user",
    project_dir: str | None = None,
    dry_run: bool = True,
    confirm: bool = False,
    overwrite: bool = False,
    home: Path | None = None,
) -> dict[str, Any]:
    if not dry_run and not confirm:
        raise _fail(SKILL_CONFIRM_REQUIRED, "installing needs confirm")
    plan, source, root, dest = _plan(directory, harness, scope, project_dir, home, overwrite)
    extra = {k: plan[k] for k in ("harness", "scope", "target")}
    if dry_run:
        sink.record("skill.harness.install_dry_run", directory.name, actor, "success", extra, None)
        return {**plan, "dry_run": True, "written": False}
    sink.record("skill.harness.installed", directory.name, actor, "success", {**extra, "overwrite": plan["would_overwrite"]}, None)
    try:
        root.mkdir(parents=True, exist_ok=True, mode=0o700)
        if root.is_symlink():
            raise _fail(INSTALL_PATH_ESCAPE, "the skill folder is a symbolic link")
        tmp = Path(tempfile.mkdtemp(prefix=TEMP_PREFIX, dir=root))
        try:
            _write_tree(tmp, source.contents)
            written = read_skill(tmp)
            if written.input_sha256 != directory.name:
                raise _fail(INSTALL_HASH_MISMATCH, "the written copy differs from the checked skill")
            backup: Path | None = None
            if dest.exists():
                backup = root / f"{LAST_BACKUP}{os.getpid()}-{dest.name}"
                os.rename(dest, backup)
            os.rename(tmp, dest)
            if backup is not None:
                shutil.rmtree(backup, ignore_errors=True)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)
    except OSError as exc:
        raise _fail(SKILL_IO_ERROR, f"cannot install the skill ({exc.strerror})") from exc
    _log(directory, {"action": "install", "at": _now(), "actor_kind": actor, "harness": harness, "scope": scope, "target": str(dest), "input_sha256": directory.name})
    return {**plan, "dry_run": False, "written": True}


def uninstall(
    directory: Path,
    sink: AuditSink,
    actor: str,
    *,
    harness: str = "claude-code",
    scope: str = "user",
    project_dir: str | None = None,
    dry_run: bool = True,
    confirm: bool = False,
    home: Path | None = None,
) -> dict[str, Any]:
    if not dry_run and not confirm:
        raise _fail(SKILL_CONFIRM_REQUIRED, "uninstalling needs confirm")
    root = target_root(harness, scope, project_dir, home)
    _, name = _verified_source(directory)
    dest = _safe_destination(root, name)
    last = [e for e in _installs(directory) if e.get("target") == str(dest)]
    if not last or last[-1].get("action") != "install" or not dest.is_dir():
        raise _fail(UNINSTALL_NOT_OURS, "this folder was not installed by CFA4 (no install record)")
    if read_skill(dest).input_sha256 != directory.name:
        raise _fail(INSTALL_HASH_MISMATCH, "the installed copy was changed after the install; it is not removed")
    result = {"input_sha256": directory.name, "name": name, "harness": harness, "scope": scope, "target": str(dest)}
    extra = {k: result[k] for k in ("harness", "scope", "target")}
    if dry_run:
        sink.record("skill.harness.uninstall_dry_run", directory.name, actor, "success", extra, None)
        return {**result, "dry_run": True, "written": False}
    sink.record("skill.harness.uninstalled", directory.name, actor, "success", extra, None)
    try:
        shutil.rmtree(dest)
    except OSError as exc:
        raise _fail(SKILL_IO_ERROR, f"cannot remove the installed skill ({exc.strerror})") from exc
    _log(directory, {"action": "uninstall", "at": _now(), "actor_kind": actor, "harness": harness, "scope": scope, "target": str(dest), "input_sha256": directory.name})
    return {**result, "dry_run": False, "written": True}
