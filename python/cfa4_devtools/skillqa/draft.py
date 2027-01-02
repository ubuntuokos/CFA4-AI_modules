# SPDX-License-Identifier: GPL-3.0-or-later
"""Skill drafts (CFA4-SKILLS-PLAN-001 18.3): a new skill, an edited copy or a mechanical merge of imported ones.

A draft is a plain folder outside the registry (``<registry>/../skill-drafts/<id>/skill``) that the user edits and
then imports like any other skill; nothing is inherited from its sources. Registry entries are only read. Source
texts are untrusted data: they are copied and their file references prefixed, never run or interpreted.
"""
from __future__ import annotations

import json
import os
import re
import secrets
import shutil
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from . import lifecycle, registry
from .errors import SKILL_INVALID_ARCHIVE, SKILL_IO_ERROR, SKILL_LIMIT_EXCEEDED, SKILL_NOT_FOUND, SkillQaError
from .frontmatter import parse_frontmatter
from .intake import DEFAULT_LIMITS, SKILL_FILE, SkillSource, read_skill

ORIGIN_KIND = "cfa4"
ORIGIN_LABEL = "created in CFA4"
MAX_DRAFTS = 100
MAX_NAME = 64
MAX_DESCRIPTION = 1024
DRAFT_ID = re.compile(r"^[0-9a-f]{16}$")
_PLAIN = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.-]*$")


@dataclass(frozen=True)
class Draft:
    ident: str
    directory: Path  # the folder that holds draft.json and skill/
    kind: str  # new | modify | merge
    derived_from: list[str]

    @property
    def skill(self) -> Path:
        return self.directory / "skill"


def drafts_root(registry_root: Path) -> Path:
    return registry_root.parent / "skill-drafts"


def scalar(value: str) -> str:
    """A front matter scalar inside the supported subset: plain, else single-quoted on one line."""
    one = " ".join(value.split())
    return one if _PLAIN.match(one) else "'" + one.replace("'", "''") + "'"


def split_tools(value: object) -> list[str]:
    """``allowed-tools`` as a list; a string is cut at the commas that are not inside parentheses."""
    if isinstance(value, list):
        return [str(v).strip() for v in value if str(v).strip()]
    out: list[str] = []
    depth, start = 0, 0
    text = value if isinstance(value, str) else ""
    for index, char in enumerate(text + ","):
        if char == "(":
            depth += 1
        elif char == ")":
            depth = max(0, depth - 1)
        elif char == "," and (depth == 0 or index == len(text)):
            if part := text[start:index].strip():
                out.append(part)
            start = index + 1
    return out


def read_head(text: str) -> tuple[str, str, list[str], int]:
    """(name, description, allowed tools, index of the first body line) of a ``SKILL.md``."""
    fm = parse_frontmatter(text)
    name = fm.values.get("name")
    description = fm.values.get("description")
    return (
        name if isinstance(name, str) else "",
        description if isinstance(description, str) else "",
        split_tools(fm.values.get("allowed-tools")),
        fm.body_start if fm.closed else 0,
    )


def compose(name: str, description: str, tools: list[str], license_name: str | None, body: str) -> str:
    lines = ["---", f"name: {scalar(name)}", f"description: {scalar(description)}"]
    if license_name:
        lines.append(f"license: {scalar(license_name)}")
    if tools:
        lines.append("allowed-tools:")
        lines += [f"  - {scalar(t)}" for t in tools]
    return "\n".join([*lines, "---", "", body.strip("\n"), ""])


def prefix_references(body: str, paths: list[str], prefix: str) -> str:
    """Put ``prefix`` before every mention of one of the source's own files or folders."""
    names = set(paths)
    for path in paths:
        parts = path.split("/")
        names.update("/".join(parts[:i]) + "/" for i in range(1, len(parts)))
    if not names:
        return body
    alternation = "|".join(re.escape(n) for n in sorted(names, key=len, reverse=True))
    # not in the middle of a longer path or word; "./x" is the same file as "x"; a final period ends a sentence
    pattern = re.compile(rf"(?<![\w./-])(?:\./)?({alternation})(?![\w-]|\.\w|(?<!/)/)")
    return pattern.sub(lambda m: prefix + m.group(1), body)


def _slug(name: str, used: set[str]) -> str:
    base = re.sub(r"[^a-z0-9_-]+", "-", name.lower()).strip("-")[:40] or "skill"
    slug, number = base, 2
    while slug in used:
        slug, number = f"{base}-{number}", number + 1
    used.add(slug)
    return slug


def _merge(sources: list[SkillSource]) -> dict[str, bytes]:
    used: set[str] = set()
    contents: dict[str, bytes] = {}
    names: list[str] = []
    descriptions: list[str] = []
    tools: list[str] = []
    licenses: set[str] = set()
    sections: list[str] = []
    total = 0
    for source in sources:
        try:
            text = source.contents[SKILL_FILE].decode("utf-8")
        except UnicodeDecodeError as exc:
            raise SkillQaError(SKILL_INVALID_ARCHIVE, f"{SKILL_FILE} of a source is not UTF-8") from exc
        name, description, allowed, start = read_head(text)
        name = name or source.input_sha256[:12]
        slug = _slug(name, used)
        others = [f.path for f in source.files if f.path != SKILL_FILE]
        names.append(name)
        if description:
            descriptions.append(description)
        tools += [t for t in allowed if t not in tools]
        licenses.add(source.frontmatter.get("license") or "")
        body = "\n".join(text.split("\n")[start:]).strip("\n")
        sections.append(f"## {' '.join(name.split())}\n\n{prefix_references(body, others, f'parts/{slug}/')}")
        for path in others:
            data = source.contents[path]
            total += len(data)
            if len(contents) >= DEFAULT_LIMITS.max_files or total > DEFAULT_LIMITS.max_total_bytes:
                raise SkillQaError(SKILL_LIMIT_EXCEEDED, "the merged skill is over the import limits")
            contents[f"parts/{slug}/{path}"] = data
    license_name = licenses.pop() if len(licenses) == 1 else ""
    merged = compose("-".join(_slug(n, set()) for n in names)[:MAX_NAME], " ".join(descriptions)[:MAX_DESCRIPTION], tools, license_name, "\n\n".join(sections))
    contents[SKILL_FILE] = merged.encode("utf-8")
    return contents


def _write(directory: Path, contents: dict[str, bytes]) -> None:
    directory.mkdir(mode=0o700)
    for rel, data in contents.items():
        dest = directory / rel
        parent = directory
        for part in Path(rel).parts[:-1]:
            parent = parent / part
            parent.mkdir(mode=0o700, exist_ok=True)
        fd = os.open(dest, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC, 0o600)
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)


def _load(registry_root: Path, ident: str) -> Draft:
    directory = drafts_root(registry_root) / ident
    if not DRAFT_ID.match(ident) or directory.is_symlink() or not (directory / "skill").is_dir():
        raise SkillQaError(SKILL_NOT_FOUND, "no such draft")
    try:
        with open(directory / "draft.json", "rb") as handle:
            info = json.loads(handle.read(64 * 1024))
        kind, derived = str(info["kind"]), [str(x) for x in info["derived_from"]]
    except (OSError, ValueError, KeyError, TypeError) as exc:
        raise SkillQaError(SKILL_IO_ERROR, "the draft cannot be read") from exc
    derived = [x for x in derived if len(x) == 64 and all(c in "0123456789abcdef" for c in x)]
    return Draft(ident, directory, kind, derived[: DEFAULT_LIMITS.max_files])


def describe(registry_root: Path, draft: Draft) -> dict[str, Any]:
    """What the editor shows: the head of ``SKILL.md`` and what the draft came from (state and licence of each)."""
    try:
        with open(draft.skill / SKILL_FILE, "rb") as handle:
            text = handle.read(DEFAULT_LIMITS.max_total_bytes).decode("utf-8", errors="replace")
    except OSError:
        text = ""
    name, description, tools, start = read_head(text)
    sources: list[dict[str, Any]] = []
    for ident in draft.derived_from:
        directory = registry_root / ident
        if directory.is_dir():
            manifest = registry.manifest(directory)
            sources.append({"input_sha256": ident, "name": manifest.get("name"), "state": lifecycle.current_state(directory), "license": manifest.get("license_declared")})
    return {
        "draft": draft.ident,
        "path": str(draft.skill),
        "kind": draft.kind,
        "name": name,
        "description": description,
        "allowed_tools": tools,
        "body_start": start,
        "sources": sources,
    }


def create(registry_root: Path, idents: list[str]) -> Draft:
    """No source: an empty template. One: an unchanged copy. Several: the mechanical merge."""
    directories = list(dict.fromkeys(registry.resolve_id(registry_root, i) for i in idents))
    sources = [read_skill(d / "source") for d in directories]
    if not sources:
        kind, contents = "new", {SKILL_FILE: compose("new-skill", "", [], None, "").encode("utf-8")}
    elif len(sources) == 1:
        kind, contents = "modify", sources[0].contents
    else:
        kind, contents = "merge", _merge(sources)
    root = drafts_root(registry_root)
    ident = secrets.token_hex(8)
    directory = root / ident
    try:
        root.mkdir(mode=0o700, parents=True, exist_ok=True)
        if sum(1 for _ in root.iterdir()) >= MAX_DRAFTS:
            raise SkillQaError(SKILL_LIMIT_EXCEEDED, f"more than {MAX_DRAFTS} drafts: discard some first")
        directory.mkdir(mode=0o700)
        try:
            _write(directory / "skill", contents)
            info = {"kind": kind, "derived_from": [d.name for d in directories], "created_at": datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")}
            (directory / "draft.json").write_text(json.dumps(info) + "\n", encoding="ascii")
            read_skill(directory / "skill")  # over the limits is an error now, not at save time
        except BaseException:
            shutil.rmtree(directory, ignore_errors=True)
            raise
    except OSError as exc:
        raise SkillQaError(SKILL_IO_ERROR, f"cannot create the draft: {exc.strerror}") from exc
    return Draft(ident, directory, kind, [d.name for d in directories])


def open_draft(registry_root: Path, ident: str) -> Draft:
    return _load(registry_root, ident)


def listing(registry_root: Path) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    try:
        names = sorted(p.name for p in drafts_root(registry_root).iterdir())
    except OSError:
        return rows
    for ident in names[:MAX_DRAFTS]:
        try:
            shown = describe(registry_root, _load(registry_root, ident))
        except SkillQaError:
            continue
        rows.append({"draft": ident, "kind": shown["kind"], "name": shown["name"]})
    return rows


def for_path(registry_root: Path, path: str | os.PathLike[str]) -> Draft | None:
    """The draft whose skill folder ``path`` is, or None for any other folder."""
    given = Path(os.path.abspath(path))
    ident = given.parent.name
    if given.name != "skill" or not DRAFT_ID.match(ident) or given != Path(os.path.abspath(drafts_root(registry_root) / ident / "skill")):
        return None
    return _load(registry_root, ident)
