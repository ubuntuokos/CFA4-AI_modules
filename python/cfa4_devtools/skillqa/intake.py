# SPDX-License-Identifier: GPL-3.0-or-later
"""Skill intake and parser (D1). The skill is untrusted data: it is listed and read, never executed.

Rules (docs/rules/never-crash.md): every size, count and depth is bounded; symbolic links, special
files and non-UTF-8 names are refused; files are opened with ``O_NOFOLLOW`` and checked after
opening, so a path swapped during the scan cannot redirect the read.
"""
from __future__ import annotations

import errno
import hashlib
import os
import stat
from dataclasses import dataclass, field
from pathlib import Path

from .errors import (
    SKILL_INVALID_ARCHIVE,
    SKILL_IO_ERROR,
    SKILL_LIMIT_EXCEEDED,
    SKILL_NOT_FOUND,
    SKILL_PATH_ESCAPE,
    SkillQaError,
)

SKILL_FILE = "SKILL.md"
EXCLUDED_DIRS = frozenset({".git"})
MAX_FRONTMATTER_BYTES = 16 * 1024
MAX_FRONTMATTER_LINES = 200
MAX_VALUE_CHARS = 1024
MAX_NAME_BYTES = 255
MAX_PATH_CHARS = 1024


@dataclass(frozen=True)
class IntakeLimits:
    """Owner-approved limits (2026-11-29): 200 files, 5 MB, 8 levels."""

    max_files: int = 200
    max_total_bytes: int = 5 * 1024 * 1024
    max_depth: int = 8


DEFAULT_LIMITS = IntakeLimits()


@dataclass(frozen=True)
class SkillFile:
    path: str  # relative, POSIX separators
    size: int
    sha256: str
    executable: bool  # recorded only; the registry copy never keeps the bit


@dataclass
class SkillSource:
    root: Path
    files: list[SkillFile]
    contents: dict[str, bytes]
    input_sha256: str
    total_bytes: int
    frontmatter: dict[str, str] = field(default_factory=dict)
    notes: list[str] = field(default_factory=list)
    license_files: list[str] = field(default_factory=list)
    git_commit: str | None = None
    excluded: list[str] = field(default_factory=list)


def _fail(code: str, detail: str) -> SkillQaError:
    return SkillQaError(code, detail)


def _check_name(name: str, rel: str) -> None:
    try:
        encoded = name.encode("utf-8")
    except UnicodeEncodeError as exc:  # undecodable bytes surface as lone surrogates
        raise _fail(SKILL_INVALID_ARCHIVE, f"file name is not valid UTF-8 under {rel or '.'}") from exc
    if not encoded or len(encoded) > MAX_NAME_BYTES:
        raise _fail(SKILL_LIMIT_EXCEEDED, f"file name length out of range under {rel or '.'}")
    if name in {".", ".."} or "/" in name or "\\" in name or any(ord(c) < 0x20 or ord(c) == 0x7F for c in name):
        raise _fail(SKILL_PATH_ESCAPE, f"unsafe file name {name!r} under {rel or '.'}")


def _open_regular(path: str, limit: int) -> bytes:
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_CLOEXEC", 0)
    try:
        fd = os.open(path, flags)
    except OSError as exc:
        raise _fail(SKILL_PATH_ESCAPE if exc.errno == errno.ELOOP else SKILL_IO_ERROR, f"cannot open {path!r}: {exc.strerror}") from exc
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode):
            raise _fail(SKILL_INVALID_ARCHIVE, f"not a regular file: {path!r}")
        if info.st_size > limit:
            raise _fail(SKILL_LIMIT_EXCEEDED, f"file larger than the remaining budget: {path!r}")
        chunks: list[bytes] = []
        remaining = limit + 1
        while remaining > 0:
            chunk = os.read(fd, min(65536, remaining))
            if not chunk:
                break
            chunks.append(chunk)
            remaining -= len(chunk)
        data = b"".join(chunks)
        if len(data) > limit:
            raise _fail(SKILL_LIMIT_EXCEEDED, f"file grew past the budget while reading: {path!r}")
        return data
    except OSError as exc:
        raise _fail(SKILL_IO_ERROR, f"cannot read {path!r}: {exc.strerror}") from exc
    finally:
        os.close(fd)


def _walk(root: str, limits: IntakeLimits, excluded: list[str]) -> list[tuple[str, str]]:
    """Return (relative POSIX path, absolute path) of every regular file, bounded and sorted."""
    found: list[tuple[str, str]] = []
    stack: list[tuple[str, str, int]] = [(root, "", 0)]
    while stack:
        directory, rel, depth = stack.pop()
        if depth > limits.max_depth:
            raise _fail(SKILL_LIMIT_EXCEEDED, f"directory nesting deeper than {limits.max_depth}")
        try:
            with os.scandir(directory) as it:
                entries = sorted(it, key=lambda e: e.name.encode("utf-8", "surrogateescape"))
        except OSError as exc:
            raise _fail(SKILL_IO_ERROR, f"cannot list {rel or '.'}: {exc.strerror}") from exc
        for entry in entries:
            _check_name(entry.name, rel)
            child_rel = f"{rel}/{entry.name}" if rel else entry.name
            if len(child_rel) > MAX_PATH_CHARS:
                raise _fail(SKILL_LIMIT_EXCEEDED, "path too long")
            try:
                if entry.is_symlink():
                    raise _fail(SKILL_PATH_ESCAPE, f"symbolic link refused: {child_rel}")
                if entry.is_dir(follow_symlinks=False):
                    if depth == 0 and entry.name in EXCLUDED_DIRS:
                        excluded.append(child_rel)
                        continue
                    stack.append((entry.path, child_rel, depth + 1))
                elif entry.is_file(follow_symlinks=False):
                    found.append((child_rel, entry.path))
                else:
                    raise _fail(SKILL_INVALID_ARCHIVE, f"special file refused: {child_rel}")
            except OSError as exc:
                raise _fail(SKILL_IO_ERROR, f"cannot inspect {child_rel}: {exc.strerror}") from exc
            if len(found) > limits.max_files:
                raise _fail(SKILL_LIMIT_EXCEEDED, f"more than {limits.max_files} files")
    found.sort(key=lambda item: item[0].encode("utf-8"))
    return found


def parse_frontmatter(text: str, notes: list[str]) -> dict[str, str]:
    """Read top-level ``key: value`` scalars of the YAML front matter. A hint, not a YAML parser.

    The full, strict validation is D2's job; here only what the registry needs (name, description,
    license) is extracted, and every oddity is noted instead of raising.
    """
    lines = text.split("\n", MAX_FRONTMATTER_LINES + 1)
    if not lines or lines[0].strip() != "---":
        notes.append("FRONTMATTER_MISSING")
        return {}
    result: dict[str, str] = {}
    closed = False
    size = 0
    for index, raw in enumerate(lines[1:], start=1):
        size += len(raw) + 1
        if index > MAX_FRONTMATTER_LINES or size > MAX_FRONTMATTER_BYTES:
            notes.append("FRONTMATTER_TOO_LONG")
            break
        line = raw.rstrip("\r")
        if line.strip() == "---":
            closed = True
            break
        if not line.strip() or line.lstrip().startswith("#") or line[0] in " \t-":
            continue
        key, sep, value = line.partition(":")
        key = key.strip()
        if not sep or not key.replace("-", "").replace("_", "").isalnum():
            notes.append("FRONTMATTER_LINE_IGNORED")
            continue
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'":
            value = value[1:-1]
        if key in result:
            notes.append(f"FRONTMATTER_DUPLICATE_KEY:{key}")
            continue
        result[key] = value[:MAX_VALUE_CHARS]
    if not closed:
        notes.append("FRONTMATTER_UNCLOSED")
    return result


def _git_commit(root: str) -> str | None:
    """Read HEAD of a checkout without running git (no subprocess, no hooks)."""
    try:
        head = Path(root, ".git", "HEAD").read_text(encoding="utf-8", errors="replace").strip()
        if head.startswith("ref: "):
            ref = head[5:].strip()
            if ".." in ref or ref.startswith("/"):
                return None
            head = Path(root, ".git", ref).read_text(encoding="utf-8", errors="replace").strip()
        if len(head) == 40 and all(c in "0123456789abcdef" for c in head):
            return head
    except OSError:
        return None
    return None


def read_skill(path: str | os.PathLike[str], limits: IntakeLimits = DEFAULT_LIMITS) -> SkillSource:
    """Read a skill directory (root holds ``SKILL.md``). Raises ``SkillQaError``; never executes anything."""
    root = os.fspath(path)
    try:
        info = os.lstat(root)
    except FileNotFoundError as exc:
        raise _fail(SKILL_NOT_FOUND, f"no such path: {root!r}") from exc
    except OSError as exc:
        raise _fail(SKILL_IO_ERROR, f"cannot inspect {root!r}: {exc.strerror}") from exc
    if stat.S_ISLNK(info.st_mode):
        # The user-given root may itself be reached through a link; resolve it once, up front.
        root = os.path.realpath(root)
        info = os.lstat(root)
    if not stat.S_ISDIR(info.st_mode):
        raise _fail(SKILL_INVALID_ARCHIVE, "a skill is a directory that holds SKILL.md")
    root = os.path.abspath(root)

    excluded: list[str] = []
    listing = _walk(root, limits, excluded)
    if not any(rel == SKILL_FILE for rel, _ in listing):
        raise _fail(SKILL_INVALID_ARCHIVE, f"{SKILL_FILE} is missing from the skill root")

    files: list[SkillFile] = []
    contents: dict[str, bytes] = {}
    total = 0
    for rel, abs_path in listing:
        data = _open_regular(abs_path, limits.max_total_bytes - total)
        total += len(data)
        try:
            executable = bool(os.stat(abs_path, follow_symlinks=False).st_mode & 0o111)
        except OSError:
            executable = False
        files.append(SkillFile(rel, len(data), hashlib.sha256(data).hexdigest(), executable))
        contents[rel] = data

    manifest = "".join(f"{f.path}\0{f.sha256}\n" for f in files)
    input_sha256 = hashlib.sha256(manifest.encode("utf-8")).hexdigest()

    notes: list[str] = []
    skill_text = contents[SKILL_FILE].decode("utf-8", errors="replace")
    if "�" in skill_text and b"\xef\xbf\xbd" not in contents[SKILL_FILE]:
        notes.append("SKILL_MD_NOT_UTF8")
    if contents[SKILL_FILE] == b"":
        notes.append("SKILL_MD_EMPTY")
    frontmatter = parse_frontmatter(skill_text, notes)
    licenses = [f.path for f in files if "/" not in f.path and f.path.upper().startswith(("LICENSE", "LICENCE", "COPYING"))]
    if any(f.executable for f in files):
        notes.append("EXECUTABLE_FILES_PRESENT")
    return SkillSource(
        root=Path(root),
        files=files,
        contents=contents,
        input_sha256=input_sha256,
        total_bytes=total,
        frontmatter=frontmatter,
        notes=notes,
        license_files=licenses,
        git_commit=_git_commit(root),
        excluded=excluded,
    )
