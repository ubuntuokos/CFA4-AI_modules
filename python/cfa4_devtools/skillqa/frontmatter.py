# SPDX-License-Identifier: GPL-3.0-or-later
"""Strict YAML-subset front matter parser (D2, decision D-Q1).

No YAML dependency and no guessing: scalars (plain, single- and double-quoted without escapes),
block scalars (``|`` and ``>``), simple string lists (block ``- item`` and flow ``[a, b]``) are read.
Every other construct is reported as ``FM_UNSUPPORTED`` and never interpreted. The input is hostile:
line count and size are bounded and the parser cannot raise.
"""
from __future__ import annotations

import re
from dataclasses import dataclass, field

MAX_LINES = 200
MAX_BYTES = 16 * 1024
MAX_VALUE_CHARS = 4096

FM_MISSING = "FM_MISSING"
FM_UNCLOSED = "FM_UNCLOSED"
FM_DUPLICATE_KEY = "FM_DUPLICATE_KEY"
FM_TAB = "FM_TAB"
FM_UNSUPPORTED = "FM_UNSUPPORTED"
FM_TOO_LONG = "FM_TOO_LONG"

_KEY = re.compile(r"^([A-Za-z0-9_][A-Za-z0-9_.-]*):(?:[ ]+(.*))?$")
_BLOCK = re.compile(r"^([|>])[+-]?[0-9]?$")

FrontValue = str | list[str]


@dataclass(frozen=True)
class FmIssue:
    code: str
    line: int  # 1-based line in SKILL.md
    detail: str


@dataclass
class FrontMatter:
    values: dict[str, FrontValue] = field(default_factory=dict)
    issues: list[FmIssue] = field(default_factory=list)
    key_lines: dict[str, int] = field(default_factory=dict)
    present: bool = False
    closed: bool = False
    body_start: int = 1  # 0-based index of the first body line


def _unquote(value: str) -> str | None:
    """Return the scalar text, or None when the form is not in the supported subset."""
    if not value:
        return ""
    quote = value[0]
    if quote in "\"'":
        if len(value) < 2 or value[-1] != quote:
            return None
        inner = value[1:-1]
        if quote == '"':
            return None if ("\\" in inner or '"' in inner) else inner
        inner = inner.replace("''", "\0")
        return None if "'" in inner else inner.replace("\0", "'")
    if quote in "&*!{@`%|>?":
        return None
    if ": " in value or value.endswith(":"):
        return None
    cut = value.find(" #")
    return value[:cut].rstrip() if cut >= 0 else value


def _flow_list(value: str) -> list[str] | None:
    if not value.endswith("]"):
        return None
    inner = value[1:-1].strip()
    if not inner:
        return []
    if any(ch in inner for ch in "[]{}\"'\\&*!"):
        # quoted items could hide commas; refuse rather than guess
        items = [part.strip() for part in inner.split(",")]
        if any(("," in p) for p in items) or any(ch in inner for ch in "[]{}&*!\\"):
            return None
        out: list[str] = []
        for item in items:
            text = _unquote(item)
            if text is None:
                return None
            out.append(text)
        return out
    out2: list[str] = []
    for item in inner.split(","):
        text = _unquote(item.strip())
        if text is None:
            return None
        out2.append(text)
    return out2


def parse_frontmatter(text: str) -> FrontMatter:
    fm = FrontMatter()
    lines = [ln.rstrip("\r") for ln in text.split("\n", MAX_LINES + 1)]
    if not lines or lines[0] != "---":
        fm.issues.append(FmIssue(FM_MISSING, 1, "the file does not start with a '---' line"))
        fm.body_start = 0
        return fm
    fm.present = True
    size = 0
    i = 1
    n = len(lines)
    while i < n:
        raw = lines[i]
        size += len(raw) + 1
        if i > MAX_LINES or size > MAX_BYTES:
            fm.issues.append(FmIssue(FM_TOO_LONG, i + 1, "front matter exceeds the line or size limit"))
            return fm
        if raw == "---":
            fm.closed = True
            fm.body_start = i + 1
            return fm
        lineno = i + 1
        if not raw.strip() or raw.lstrip().startswith("#"):
            i += 1
            continue
        if raw[0] == "\t" or (raw[0] == " " and "\t" in raw[: len(raw) - len(raw.lstrip(" \t"))]):
            fm.issues.append(FmIssue(FM_TAB, lineno, "tab in indentation"))
            i += 1
            continue
        if raw[0] == " ":
            fm.issues.append(FmIssue(FM_UNSUPPORTED, lineno, "unexpected indentation (nested structure)"))
            i += 1
            continue
        match = _KEY.match(raw)
        if not match:
            fm.issues.append(FmIssue(FM_UNSUPPORTED, lineno, "line is not a 'key: value' pair"))
            i += 1
            continue
        key = match.group(1)
        value = (match.group(2) or "").strip()
        i += 1
        # collect indented continuation lines (block scalar, block list, or rejected nesting)
        cont: list[str] = []
        is_block = bool(_BLOCK.match(value))
        while i < n and lines[i] != "---":
            cur = lines[i]
            indented = cur[:1] in (" ", "\t")
            if is_block:
                take = cur == "" or indented
            elif value == "":
                take = indented or cur.startswith("- ")
            else:
                take = indented and cur.strip() != ""
            if not take:
                break
            cont.append(cur)
            i += 1
        if any("\t" in c[: len(c) - len(c.lstrip(" \t"))] for c in cont if c.strip()):
            fm.issues.append(FmIssue(FM_TAB, lineno, "tab in indentation"))
            continue
        parsed: FrontValue | None
        bm = _BLOCK.match(value)
        if bm:
            body = [c.strip() if bm.group(1) == ">" else c for c in cont]
            if any("\t" in c[: len(c) - len(c.lstrip(" \t"))] for c in cont if c.strip()):
                fm.issues.append(FmIssue(FM_TAB, lineno, "tab in block scalar indentation"))
            indent = min((len(c) - len(c.lstrip(" ")) for c in cont if c.strip()), default=0)
            if bm.group(1) == "|":
                parsed = "\n".join(c[indent:] for c in body).strip("\n")
            else:
                parsed = " ".join(p for p in (c.strip() for c in body) if p)
        elif value == "":
            items: list[str] = []
            bad = False
            for c in cont:
                if not c.strip():
                    continue
                if c.startswith("\t") or c.startswith(" \t"):
                    fm.issues.append(FmIssue(FM_TAB, lineno, "tab in list indentation"))
                    bad = True
                    continue
                stripped = c.lstrip(" ")
                if stripped.startswith("- "):
                    text_item = _unquote(stripped[2:].strip())
                    if text_item is None:
                        bad = True
                        continue
                    items.append(text_item)
                else:
                    bad = True
            if bad:
                fm.issues.append(FmIssue(FM_UNSUPPORTED, lineno, f"key '{key}' uses an unsupported nested structure"))
                parsed = None
            else:
                parsed = items if items else ""
        elif value.startswith("["):
            parsed = _flow_list(value)
            if cont and parsed is not None:
                parsed = None
        else:
            parsed = _unquote(value)
            if cont and parsed is not None:
                parsed = None  # plain scalars spanning lines are not supported
        if parsed is None:
            if not any(iss.line == lineno and iss.code == FM_UNSUPPORTED for iss in fm.issues):
                fm.issues.append(FmIssue(FM_UNSUPPORTED, lineno, f"value of '{key}' is not in the supported subset"))
            continue
        if key in fm.values or key in fm.key_lines:
            fm.issues.append(FmIssue(FM_DUPLICATE_KEY, lineno, f"duplicate key '{key}'"))
            continue
        fm.key_lines[key] = lineno
        if isinstance(parsed, str):
            parsed = parsed[:MAX_VALUE_CHARS]
        else:
            parsed = [p[:MAX_VALUE_CHARS] for p in parsed[:200]]
        fm.values[key] = parsed
    fm.issues.append(FmIssue(FM_UNCLOSED, 1, "the closing '---' line is missing"))
    fm.body_start = n
    return fm
