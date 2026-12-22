#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Machine checks for the AGENTS.md rules that can be checked mechanically.

CFA4-DEV-RULES-BEFEJEZES-001, 3rd stage: these rules carry the tag `[CI: rules_guard]`.

    R5.11  a prebuilt FFmpeg is downloaded only from ubuntuokos/CFA--ffmpeg Releases
           (or through $CFA4_FFMPEG_PREBUILT_REPO), never from "latest"
    R4.5   no new font file (.ttf, .otf, .ttc, .woff, .woff2)
    R5.6   no conda, mamba or micromamba: no environment file, no install command, no setup action
    R5.1   GitHub workflows run only on Ubuntu x86_64 runners and name no other target
    R6.4   no tracked file larger than 5 MiB

Only files tracked by git are checked. Exceptions are listed in
scripts/ci/rules_guard_allow.txt, one per line: `RULE GLOB  # reason` (fnmatch glob on the
repository-relative path). Runs without network or compilation (fits the fast, non-compiling
cfa4-gate). Exit code 0: clean; 1: a rule is broken (each finding on its own line); 2: usage error.

    rules_guard.py [REPO_ROOT]
"""

from __future__ import annotations

import bisect
import fnmatch
import itertools
import os
import re
from collections import Counter
import shlex
import stat
import string
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

ALLOW_FILE = Path("scripts/ci/rules_guard_allow.txt")
RULES = ("R5.11", "R4.5", "R5.6", "R5.1", "R6.4")
MAX_BYTES = 5 * 1024 * 1024
# Text is read up to the size limit, so every file the size rule lets through is also scanned.
MAX_TEXT_BYTES = MAX_BYTES

FFMPEG_HOME = "ubuntuokos/CFA--ffmpeg"
FFMPEG_REPO_VARS = ("${CFA4_FFMPEG_PREBUILT_REPO}", "$CFA4_FFMPEG_PREBUILT_REPO")
FFMPEG_ENV = "packaging/ffmpeg-version.env"
# Hosts from which FFmpeg source code (not a prebuilt build) may be fetched, and GitHub itself
# (GitHub release URLs are checked by RELEASE_URL).
# Hosts that publish only FFmpeg source code (no prebuilt binaries).
FFMPEG_SOURCE_HOSTS = ("ffmpeg.org", "www.ffmpeg.org", "git.ffmpeg.org", "code.ffmpeg.org")
GITHUB_HOSTS = ("github.com", "api.github.com", "objects.githubusercontent.com", "codeload.github.com")
FONT_SUFFIXES = (".ttf", ".otf", ".ttc", ".woff", ".woff2")
TEXT_SUFFIXES = (".sh", ".bash", ".py", ".yml", ".yaml", ".toml", ".md", ".txt", ".env", ".cfg", ".ini", ".json")
SCRIPT_SUFFIXES = (".sh", ".bash", ".py", ".yml", ".yaml", ".toml", ".cfg", ".ini")
CONDA_FILES = ("environment.yml", "environment.yaml", ".condarc", "conda-lock.yml", "conda-lock.yaml")

RELEASE_URL = re.compile(
    r"github\.com/(\$\{?[A-Za-z_][A-Za-z0-9_]*\}?|[^/\s\"'`$]+/[^/\s\"'`]+)/releases/(download|latest)\b([^\s\"'`)]*)"
)
GH_DOWNLOAD = re.compile(r"\bgh[ \t]+release[ \t]+download\b")  # a newline ends the command
# `gh release download` options that take a value; every other option is a switch.
GH_VALUE_FLAGS = ("-R", "--repo", "-p", "--pattern", "-D", "--dir", "-O", "--output", "-A", "--archive")
# A shell control operator ends the gh command (`;`, `&&`, `||`, `|`, `&`, `(`, `)`).
GH_CONTROL = frozenset(";&|()")
# Quoted words are matched first and kept, so a `>` or `#` inside quotes stays. Outside quotes a redirection
# and its target (`> log`, `2>&1`, `&>/dev/null`, `<in`) are skipped, and a word-initial `#` starts a comment;
# after an escaped blank (`\ #x`) the `#` is part of the word.
SHELL_STRIP = re.compile(
    r"'[^']*'|\"(?:[^\"\\]|\\.)*\""
    r"|(?<!\S)(?<!\\\s)(?:\d*(?:>>|>&|<&|<<|<>|>\||[<>])|&>>?)\s*(?:'[^']*'|\"[^\"]*\"|[^\s;&|()]+)"
    r"|(?<!\S)(?<!\\\s)#.*"
)
# What can stand before the command word of a simple command: a workflow `run:` key (with an opening quote),
# a Makefile recipe prefix (`@`, `-`, `+`), keywords and command prefixes, and variable assignments.
RUN_KEY = re.compile(r"^\s*(?:-\s+)?run:\s*")
# GNU make drops `@`, `-`, `+` and the blanks after them; a lone `- ` is a YAML list item, not a prefix.
RECIPE_PREFIX = re.compile(r"^\s*(?=[@+-]*[@+]|-\S)[@+-]+\s*")
# In a Makefile every recipe prefix, a lone `- ` too, is dropped before the command runs.
MAKE_RECIPE_PREFIX = re.compile(r"^\s*[@+-]+\s*")
# `command curl …` runs curl; the query form `command -v curl` names it only (`-v` is then the command word).
COMMAND_PREFIXES = frozenset(
    {
        "then",
        "do",
        "else",
        "elif",
        "if",
        "while",
        "until",
        "sudo",
        "exec",
        "time",
        "xargs",
        "env",
        "command",
        "RUN",
        "!",
    }
)
ASSIGNMENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*=")
FETCH_TOOLS = frozenset({"curl", "wget"})
CONDA_TOOLS = frozenset({"conda", "mamba", "micromamba"})
# Every URL on a curl/wget line is checked (one command can download several files).
ANY_URL = re.compile(r"\bhttps?://([^/\s\"'`:]+)(\S*)")
CONDA_CMD = re.compile(r"\b(?:conda|mamba|micromamba)\s+(?:install|create|env|activate|run|update|config|init)\b")
CONDA_ACTION = re.compile(r"uses:\s*[\"']?(?:conda-incubator/setup-miniconda|mamba-org/)")
RUNS_ON = re.compile(r"^\s*[\"']?runs-on[\"']?:\s*(.+)$")
RUNS_ON_BLOCK = re.compile(r"^\s*[\"']?runs-on[\"']?:\s*$")
FOREIGN_TARGET = re.compile(
    r"\b(?:windows-(?:latest|\d{4})|macos-(?:latest|\d+)|ubuntu-[\d.]+-arm|ubuntu-latest-arm"
    r"|aarch64-[a-z]|armv7-[a-z]|riscv64[a-z]*-[a-z]|[a-z0-9_]+-apple-darwin|[a-z0-9_]+-pc-windows"
    r"|wasm32-[a-z]|[a-z0-9_]+-unknown-freebsd|[a-z0-9_]+-linux-android)",
    re.IGNORECASE,
)
# Command substitutions nested deeper than this are not unpicked (no unbounded recursion).
MAX_NESTING = 32
# A YAML mapping key (optionally a list item) and the rest of its line.
YAML_KEY = re.compile(r"^\s*(?:-\s+)?([A-Za-z0-9_.-]+):(?:\s+(.*))?$")
# `runs-on: ${{ matrix.KEY }}`: the values of that matrix key are runners too.
RUNS_ON_MATRIX = re.compile(r"\$\{\{\s*matrix\.([A-Za-z0-9_-]+)\s*\}\}")


@dataclass(frozen=True)
class Finding:
    rule: str
    path: str
    message: str
    line: int | None = None

    def __str__(self) -> str:
        where = self.path if self.line is None else f"{self.path}:{self.line}"
        return f"{self.rule} {where}: {self.message}"


def git_env() -> dict[str, str]:
    """The environment without the GIT_* variables that would point git at another repository or index."""
    return {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}


def tracked_files(root: Path) -> list[str]:
    out = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z"], capture_output=True, check=True, env=git_env()
    ).stdout.decode("utf-8", "surrogateescape")
    return [p for p in out.split("\0") if p]


def load_allow(root: Path) -> list[tuple[str, str]]:
    path = root / ALLOW_FILE
    if not path.is_file():
        return []
    allow: list[tuple[str, str]] = []
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        parts = line.split()
        if len(parts) != 2 or parts[0] not in RULES:
            raise ValueError(f"{ALLOW_FILE}:{lineno}: expected `RULE GLOB` with RULE one of {', '.join(RULES)}")
        allow.append((parts[0], parts[1]))
    return allow


def allowed(allow: list[tuple[str, str]], rule: str, path: str) -> bool:
    return any(r == rule and fnmatch.fnmatchcase(path, glob) for r, glob in allow)


def regular_file_size(root: Path, path: str) -> int | None:
    """The size of a regular file; None for a missing file (deleted, not committed) or a symlink/special file.

    Any other error (e.g. a permission error on the file or a parent directory) raises ValueError (exit code 2)
    instead of skipping the file: `Path.is_file()` would report such a file as missing.
    """
    try:
        info = (root / path).lstat()
    except FileNotFoundError:
        return None
    except OSError as err:
        raise ValueError(f"{path}: cannot be checked ({err})") from err
    return info.st_size if stat.S_ISREG(info.st_mode) else None


def read_text(root: Path, path: str) -> str | None:
    """The file's text; None only for a file that is deliberately not scanned (missing, a symlink, too big).

    A file that should be scanned but cannot be read or decoded raises ValueError (exit code 2), so a
    broken file never passes as clean.
    """
    size = regular_file_size(root, path)
    if size is None or size > MAX_TEXT_BYTES:
        return None
    try:
        return (root / path).read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as err:
        raise ValueError(f"{path}: cannot be read as UTF-8 text ({err})") from err


def configured_ffmpeg_repo(root: Path) -> str | None:
    """The value of CFA4_FFMPEG_PREBUILT_REPO in packaging/ffmpeg-version.env, if the file sets it."""
    text = read_text(root, FFMPEG_ENV)
    if text is None:
        return None
    value: str | None = None
    for raw in text.splitlines():
        line = raw.split("#", 1)[0].strip()
        line = line.removeprefix("export ").strip()
        if line.startswith("CFA4_FFMPEG_PREBUILT_REPO="):
            value = line.split("=", 1)[1].strip().strip("\"'")
    return value


def ffmpeg_repo_ok(repo: str, configured: str | None) -> bool:
    """A literal repository must be the FFmpeg home; the variable must be set to it in the .env file."""
    if repo in FFMPEG_REPO_VARS:
        return configured == FFMPEG_HOME
    return repo == FFMPEG_HOME


# Quoted words are kept; a word-initial `#` outside quotes starts a comment (redirections are kept, since a
# redirection target can run a command: `>"$(conda info --base)/log"`).
COMMENT_STRIP = re.compile(r"'[^']*'|\"(?:[^\"\\]|\\.)*\"|(?<!\S)(?<!\\\s)#.*")


def strip_comments(text: str) -> str:
    """The text without shell comments; quoted words and redirections are kept as they are."""
    return COMMENT_STRIP.sub(lambda m: m.group(0) if m.group(0)[0] in "'\"" else " ", text)


def strip_shell(text: str) -> str:
    """The text without redirections and comments; quoted words are kept as they are."""
    return SHELL_STRIP.sub(lambda m: m.group(0) if m.group(0)[0] in "'\"" else " ", text)


def quote_end(text: str, start: int) -> int:
    """The index just past the quote that closes the one at `start`; `\\"` does not close a double quote."""
    quote = text[start]
    i = start + 1
    while i < len(text):
        if quote == '"' and text[i] == "\\":
            i += 2
            continue
        if text[i] == quote:
            return i + 1
        i += 1
    return len(text)


def substitution_end(text: str, start: int) -> int:
    """The index just past the `)` that closes the `$(` ending at `start`; quotes inside are skipped."""
    depth = 1
    i = start
    while i < len(text):
        c = text[i]
        if c == "\\":
            i += 2
            continue
        if c in "'\"":
            i = quote_end(text, i)
            continue
        if c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    return len(text)


PRINT_TOKEN = re.compile(r"[^\s;&|(`]+|[;&|(`]")


def printed_at(words: str, positions: list[int]) -> list[bool]:
    """For each position (ascending), whether the command word before it (skipping its `-x` options) is echo
    or printf, so quoted text there is only printed. One forward pass over the words of the line, however
    many positions there are (a backward scan per position would be quadratic on long blanked quotes)."""
    result: list[bool] = []
    state = False  # the words so far end in echo/printf followed only by options
    k = 0
    for token in PRINT_TOKEN.finditer(words):
        while k < len(positions) and positions[k] <= token.start():
            result.append(state)
            k += 1
        word = token.group(0)
        while k < len(positions) and positions[k] < token.end():
            part = word[: positions[k] - token.start()]
            result.append(state if part.startswith("-") and part[1:].isalpha() else part in ("echo", "printf"))
            k += 1
        if word in ("echo", "printf"):
            state = True
        elif not (state and word.startswith("-") and word[1:].isalpha()):
            state = False
    result.extend([state] * (len(positions) - k))
    return result


def command_words(text: str, depth: int = 0) -> str:
    """The text with quoted strings blanked, except command substitutions inside double quotes.

    `echo "if curl …"` names curl only as text; `"$(curl …)"` and `"$(curl "url")"` run it.
    The result has the same length as the text, so a match in it is at the same place in the text.
    Past MAX_NESTING levels of `$(…)` the text is kept as it is (the stricter reading, R0.1).
    """
    if depth > MAX_NESTING:
        return text
    out: list[str] = []
    i = 0
    in_double = False
    while i < len(text):
        c = text[i]
        if c == "\\":
            pair = text[i : i + 2]
            out.append(" " * len(pair) if in_double else pair)
            i += len(pair)
        elif not in_double and c == "'":
            end = quote_end(text, i)
            out.append(" " * (end - i))
            i = end
        elif c == '"':
            in_double = not in_double
            out.append(" ")
            i += 1
        elif in_double and text.startswith("$(", i):
            end = substitution_end(text, i + 2)
            closed = text[end - 1 : end] == ")" and end > i + 2
            inner = text[i + 2 : end - 1] if closed else text[i + 2 : end]
            out.append("$(" + command_words(inner, depth + 1) + (")" if closed else ""))
            i = end
        elif in_double and c == "`":
            close = text.find("`", i + 1)
            end = len(text) if close < 0 else close
            out.append("`" + command_words(text[i + 1 : end], depth + 1) + ("`" if close >= 0 else ""))
            i = end + 1 if close >= 0 else end
        else:
            out.append(c if not in_double else " ")
            i += 1
    return "".join(out)


def has_argument(text: str, at: int) -> bool:
    """Whether the command word ending at `at` is followed by a subcommand or option (a word starting with a
    letter or `-`) or by a redirection (`tool>/tmp/log sub`, `tool 2>/dev/null sub`): a redirected word
    is run as a command, not prose. Reads only the next word.
    """
    n = len(text)
    j = at
    while j < n and text[j] in " \t":  # a newline ends the command
        j += 1
    k = j
    while k < n and text[k].isdigit():
        k += 1  # the file descriptor of `2>`
    return j < n and (text[j].isalpha() or text[j] == "-" or (k < n and text[k] in "<>"))


@dataclass
class _Scope:
    """What a `$(`, a backtick or a `(` interrupted, restored at its close."""

    closer: str
    in_double: bool
    expecting: bool
    word: list[str]
    in_word: bool
    word_at_command: bool
    word_start: int
    redirect: bool


# YAML double-quoted escapes: `\\x41` (2 hex digits), `\\u0041` (4), `\\U00000041` (8), and the one-letter ones.
YAML_HEX_ESCAPES = {"x": 2, "u": 4, "U": 8}
YAML_ESCAPES = {
    "0": "\x00",
    "a": "\x07",
    "b": "\x08",
    "t": "\t",
    "\t": "\t",
    "n": "\n",
    "v": "\x0b",
    "f": "\x0c",
    "r": "\r",
    "e": "\x1b",
    "N": "\x85",
    "_": "\xa0",
    "L": "\u2028",
    "P": "\u2029",
}


def yaml_decoded(value: str) -> tuple[str, list[int]]:
    """A YAML scalar as the text YAML gives (`'it''s'` is `it's`, `"a\\"b"` is `a"b`, `"\\x63url"` is `curl`;
    an escaped newline `\\n`, also `\\x0a`, stays a newline, which ends a command and a shell comment), and for each
    character of it, plus one past the end, its index in `value`, so that findings still point into the source.
    A plain scalar is returned as it is; text after a closing quote is dropped."""
    quote = value[:1]
    if quote not in ("'", '"'):
        return value, list(range(len(value) + 1))
    out: list[str] = []
    positions: list[int] = []
    i = 1
    while i < len(value):
        char = value[i]
        if quote == "'" and char == "'":
            if value[i + 1 : i + 2] != "'":
                break
            i += 1  # `''` is one quote
        elif quote == '"' and char == "\\" and i + 1 < len(value):
            escape = value[i + 1]
            digits = YAML_HEX_ESCAPES.get(escape, 0)
            code = value[i + 2 : i + 2 + digits]
            if digits and len(code) == digits and all(c in string.hexdigits for c in code):
                decoded = chr(min(int(code, 16), sys.maxunicode))
                step = 2 + digits
            else:
                decoded = YAML_ESCAPES.get(escape, escape)
                step = 2
            out.append(" " if decoded == "\t" else decoded)
            positions.append(i)
            i += step
            continue
        elif quote == '"' and char == '"':
            break
        out.append(value[i])
        positions.append(i)
        i += 1
    positions.append(i)
    return "".join(out), positions


def flow_item_brace(line: str) -> int:
    """The index of the `{` of a YAML flow-mapping list item (`- {…}`, `-   {…}`, `-\\t{…}`), or -1."""
    item = line.lstrip(" \t")
    if item[:1] == "-" and item[1:2] in (" ", "\t") and item[1:].lstrip(" \t").startswith("{"):
        return line.index("{")
    return -1


def run_value(line: str) -> tuple[int, int] | None:
    """Where the YAML `run` value of a workflow line is: (start, end) indexes of the value of a flow-mapping step
    (`- {shell: sh, run: 'cmd'}`, also `{…}` on the line after a bare `-`) or of a `run:` key; (-1, -1) for a
    flow-mapping step without `run` (no command on the line); None for any other line."""
    brace = flow_item_brace(line)
    flow = line.lstrip(" \t").startswith("{")  # `{run: …}` on the line after a bare `-`
    base = brace if brace >= 0 else (line.index("{") if flow else -1)
    span = flow_spans(line[base:]).get("run") if base >= 0 else None
    if brace >= 0 and span is None:
        return -1, -1
    if span is not None:
        start, end = base + span[0], base + span[1]
        while start < end and line[start] in " \t":
            start += 1
        while end > start and line[end - 1] in " \t":
            end -= 1
        return start, end
    key = RUN_KEY.match(line)
    return (key.end(), len(line)) if key else None


def decoded_line(line: str) -> tuple[str, list[int]]:
    """The line with its YAML `run` value decoded as YAML gives it to the shell (see `yaml_decoded`), and for
    each character, plus one past the end, its index in `line`. Any other line is returned as it is."""
    span = run_value(line)
    if span is None or span[0] < 0:
        return line, list(range(len(line) + 1))
    start, end = span
    text, positions = yaml_decoded(line[start:end])
    text = blank_shell_comments(text)
    source = list(range(start)) + [start + at for at in positions[:-1]] + list(range(end, len(line) + 1))
    return line[:start] + text + line[end:], source


def blank_shell_comments(text: str) -> str:
    """`text` (shell lines) with each comment, a `#` starting a word outside quotes up to the end of its line,
    replaced by spaces of the same length, so that its URLs and names are not searched and indexes stay the
    same. One linear scan. An escaped character belongs to its word (`x\\ #tag` has no comment), and a
    `$(…)` or backquoted command has its own quote state (`"$(echo " #tag")"`, `` "`echo " #tag"`" ``: the `#`
    is quoted inside the substitution)."""
    out = list(text)
    quote = ""
    # The quote state and the open parentheses outside each `$(` or backquote that is still open, and which of
    # the two opened it.
    frames: list[tuple[str, int, str]] = []
    parens = 0
    escaped = -1  # index of the last character taken literally by a backslash
    i = 0
    n = len(text)
    while i < n:
        char = text[i]
        if char == "\\" and quote != "'":
            escaped = i + 1
            i += 2
            continue
        if quote == "'":
            if char == "'":
                quote = ""
        elif char == "`":
            # A backquote closes the innermost backquoted command whatever its inner quotes, else opens one.
            if frames and frames[-1][2] == "`":
                quote, parens, _ = frames.pop()
            elif len(frames) < MAX_NESTING:
                frames.append((quote, parens, "`"))
                quote = ""
                parens = 0
        elif char == "$" and text.startswith("$(", i) and len(frames) < MAX_NESTING:
            frames.append((quote, parens, "("))
            quote = ""
            parens = 0
            i += 2
            continue
        elif quote == '"':
            if char == '"':
                quote = ""
        elif char in "'\"":
            quote = char
        elif char == "(":
            parens += 1
        elif char == ")":
            if parens:
                parens -= 1
            elif frames and frames[-1][2] == "(":
                quote, parens, _ = frames.pop()
        elif char == "#" and (i == 0 or (i - 1 != escaped and (text[i - 1].isspace() or text[i - 1] in ";&|()<>"))):
            stop = text.find("\n", i)
            stop = n if stop < 0 else stop
            if frames and frames[-1][2] == "`":
                # A comment in a backquoted command ends at its closing backquote, which is then read.
                tick = text.find("`", i, stop)
                stop = stop if tick < 0 else tick
            out[i:stop] = " " * (stop - i)
            i = stop
            continue
        i += 1
    return "".join(out)


def command_line_end(text: str, start: int, end: int) -> int:
    """The index of the first newline in `text[start:end]` outside quotes and not escaped (a newline inside
    `'ffmpeg\\ncache'` is part of the argument), or `end`."""
    quote = ""
    i = start
    while i < end:
        char = text[i]
        if char == "\\" and quote != "'":
            i += 2
            continue
        if quote:
            if char == quote:
                quote = ""
        elif char in "'\"":
            quote = char
        elif char == "\n":
            return i
        i += 1
    return end


def drop_continuations(text: str) -> str:
    """`text` without its backslash-newline pairs outside single quotes, as the shell joins continued lines
    (`download \\` + newline + `latest` gives the tag `latest`); a quoted newline stays."""
    return joined_continuations(text)[0]


def joined_continuations(text: str) -> tuple[str, list[int]]:
    """`drop_continuations(text)` and, for each kept character, its index in `text`."""
    out: list[str] = []
    source: list[int] = []
    quote = ""
    i = 0
    n = len(text)
    while i < n:
        char = text[i]
        if char == "\\" and quote != "'" and i + 1 < n:
            if text[i + 1] != "\n":
                out.append(text[i : i + 2])
                source.extend((i, i + 1))
            i += 2
            continue
        if quote and char == quote:
            quote = ""
        elif not quote and char in "'\"":
            quote = char
        out.append(char)
        source.append(i)
        i += 1
    return "".join(out), source


def shell_unquoted(text: str) -> tuple[str, list[int]]:
    """`text` with its quote characters and escaping backslashes removed, as the shell joins a word
    (`"gh"`, `'gh'` and `g\\h` are all `gh`; a backslash-newline outside single quotes joins lines), and for
    each kept character its index in `text`."""
    kept: list[str] = []
    source: list[int] = []
    quote = ""
    i = 0
    n = len(text)
    while i < n:
        char = text[i]
        if char == "\\" and quote != "'" and i + 1 < n:
            if text[i + 1] != "\n":  # a backslash-newline is a line continuation: both go
                kept.append(text[i + 1])
                source.append(i + 1)
            i += 2
            continue
        if quote and char == quote:
            quote = ""
        elif not quote and char in "'\"":
            quote = char
        else:
            kept.append(char)
            source.append(i)
        i += 1
    return "".join(kept), source


# Every line is read both as bash and as POSIX sh (dash) would read it, and a finding in either counts (the
# stricter reading, R0.1; owner decision 2026-12-19): which shell a file, step or recipe really uses is not
# worked out. The two differ for example in `&>` (bash: redirection; sh: `&` then `>`).
SHELL_READINGS: tuple[bool, ...] = (True, False)


# Characters that never change the scanner's state inside or at the start of a word.
PLAIN_RUN = re.compile(r"""[^\\$`'"<>&;|()#\s]+""")


def command_segments(
    line: str,
    tools: frozenset[str],
    needs_argument: bool = False,
    makefile: bool = False,
    first: bool = False,
    bash: bool = True,
) -> list[tuple[int, int]]:
    """The simple commands on the line whose command word is one of `tools`: (start, end) indexes into the
    line, from that word to the end of its command.

    A linear, character-by-character shell scan (no backtracking regex): `;`, `&`, `|`, `(`, `)`, `$(` and
    backticks start a new command; keywords, command prefixes (`sudo`, `env`, `xargs`…) and assignments
    (`TMP=$(mktemp)`, `N=$((1+2))`, `X="a;b"`, `X=a\\;b`) may stand before the command word. Quoted text is
    an argument, except command substitutions inside double quotes. With `needs_argument`, the tool must be
    followed by a word starting with a letter or `-` (a subcommand). A command ends at `;`, `&`, `|` or the
    close of the substitution or subshell it runs in. With `first`, the scan stops at the first match (its
    segment then ends there).
    """
    span = run_value(line)
    source: list[int]  # the index in `line` of each character of `text`, plus one past its end
    if span is not None and span[0] < 0:
        return []  # a flow-mapping step without `run`: no command on the line
    if span is not None:
        # A YAML `run` value (a `run:` key or a flow-mapping step's `run`) is the command line itself, as YAML
        # decodes it; the rest of a flow-mapping step is not a command.
        start, end = span
        text, positions = yaml_decoded(line[start:end])
        source = [start + at for at in positions]
    else:
        text = (MAKE_RECIPE_PREFIX if makefile else RECIPE_PREFIX).sub("", line, count=1)
        offset = len(line) - len(text)  # only a prefix was cut; the rest keeps the line's indexes
        source = [offset + at for at in range(len(text) + 1)]
    n = len(text)
    stack: list[_Scope] = []
    expecting = True
    in_double = False
    word: list[str] = []
    in_word = False
    word_at_command = False
    word_start = 0
    redirect = False  # the next word is a redirection target, not a command word
    i = 0
    open_segments: list[tuple[int, int]] = []  # (start, nesting depth) of matched commands not yet ended
    segments: list[tuple[int, int]] = []

    def add(chars: str) -> None:
        nonlocal in_word, word_at_command, word_start
        if not in_word:
            in_word = True
            word_at_command = expecting
            word_start = i
        word.append(chars)

    def close_segments(depth: int, at: int) -> None:
        """End the matched commands nested at `depth` or deeper at index `at`."""
        while open_segments and open_segments[-1][1] >= depth:
            start, _ = open_segments.pop()
            segments.append((source[start], source[at]))

    def end_word(at: int) -> bool:
        nonlocal in_word, expecting, word, redirect
        if not in_word:
            return False
        text_of_word = "".join(word)
        in_word = False
        word = []
        if redirect:
            redirect = False  # `> file cmd`: the target is skipped, the command word is still expected
            return False
        if not word_at_command:
            return False
        name = text_of_word.rsplit("/", 1)[-1]
        if name in COMMAND_PREFIXES or ASSIGNMENT.match(text_of_word):
            expecting = True
            return False
        expecting = False
        if name not in tools:
            return False
        if needs_argument:
            if not has_argument(text, at):
                return False
        open_segments.append((word_start, len(stack)))
        return True

    def open_scope(closer: str) -> None:
        nonlocal in_double, expecting, word, in_word, redirect
        stack.append(_Scope(closer, in_double, expecting, word, in_word, word_at_command, word_start, redirect))
        in_double = False
        expecting = True
        word = []
        in_word = False
        redirect = False

    def close_scope() -> None:
        nonlocal in_double, expecting, word, in_word, word_at_command, word_start, redirect
        scope = stack.pop()
        close_segments(len(stack) + 1, i)
        in_double = scope.in_double
        expecting = scope.expecting
        word = scope.word
        in_word = scope.in_word
        word_at_command = scope.word_at_command
        word_start = scope.word_start  # a word that a substitution interrupted still starts where it began
        redirect = scope.redirect
        if scope.closer != "(":
            # The substitution's output is part of a word: `X=$(a)` stays an assignment, `$(a) b` runs it.
            add("$")
        else:
            expecting = False

    while i < n:
        if first and open_segments:
            break  # one match answers runs_command; the segment's end is not needed
        c = text[i]
        if c == "\\":
            if text[i + 1 : i + 2] != "\n":  # a backslash-newline joins lines: `cu\` + newline + `rl` is curl
                add(text[i : i + 2])
            i += 2
        elif text.startswith("$(", i):
            open_scope(")")
            i += 2
        elif c == "`":
            if stack and stack[-1].closer == "`":
                end_word(i)
                close_scope()
            else:
                open_scope("`")
            i += 1
        elif c == ")" and stack and stack[-1].closer in ")(" and not in_double:
            end_word(i)
            close_scope()
            i += 1
        elif in_double:
            if c == '"':
                in_double = False
            else:
                add(c)
            i += 1
        elif c == "'":
            end = quote_end(text, i)
            add(text[i + 1 : end - 1])
            i = end
        elif c == '"':
            add("")
            in_double = True
            i += 1
        elif (c in "<>" or (bash and text.startswith("&>", i))) and not text.startswith("(", i + 1 + (c == "&")):
            # In bash `&>`/`&>>` redirect both streams; in a POSIX sh (dash) the `&` ends the command.
            # A redirection (`>`, `2>>`, `>&2`, `<<EOF`): its operator and target are not command words, but
            # a substitution in the target still runs (`>"$(conda info --base)/log"`). `<(…)`/`>(…)` run
            # their command and are read as a subshell.
            if in_word and not redirect and "".join(word).isdigit():
                in_word = False  # the file descriptor of `2>`
                word = []
            else:
                end_word(i)
            i += 1
            while i < n and text[i] in "<>&|":
                i += 1
            redirect = True
        elif c == "#" and not in_word:
            # A shell comment (`# it's`) runs to the end of the line: its words are no command, its quotes
            # open nothing. Inside a word (`a#b`, `${#x}`) `#` is a plain character.
            end = text.find("\n", i)
            end = n if end < 0 else end
            if stack and stack[-1].closer == "`":
                # In a backquoted command the comment ends at the closing backquote, which is then read.
                tick = text.find("`", i, end)
                end = end if tick < 0 else tick
            i = end
        elif c == "(" or c == ")" or c in ";&|\n" or c.isspace():
            end_word(i)
            if c == "(":
                open_scope("(")
            elif c in ";&|)\n":
                close_segments(len(stack), i)
                expecting = True
            i += 1
        else:
            plain = PLAIN_RUN.match(text, i)  # a run of ordinary word characters is added at once
            chunk = plain.group() if plain else c
            add(chunk)
            i += len(chunk)
    end_word(n)
    close_segments(0, n)
    return segments


def runs_command(
    line: str,
    tools: frozenset[str],
    needs_argument: bool = False,
    makefile: bool = False,
) -> bool:
    """Whether one of `tools` is the command word of a simple command on the line (see command_segments), in
    either shell reading (SHELL_READINGS)."""
    return any(
        command_segments(line, tools, needs_argument, makefile, first=True, bash=bash) for bash in SHELL_READINGS
    )


def yaml_key(line: str) -> str:
    """A YAML line without its trailing comment and surrounding spaces (`defaults:  # x` -> `defaults:`)."""
    for index, char in enumerate(line):
        if char == "#" and (index == 0 or line[index - 1] in " \t"):
            return line[:index].strip()
    return line.strip()


def flow_spans(text: str) -> dict[str, tuple[int, int]]:
    """The top-level keys of a YAML flow mapping that starts `text` (`{run: {shell: sh}, x: 'a,b'}`) and the
    (start, end) indexes of each raw value in `text`. In double quotes a backslash escapes the next character.
    Anything that does not start with `{` gives no keys."""
    if not text.startswith("{"):
        return {}
    spans: dict[str, tuple[int, int]] = {}
    depth = 0
    start = 1
    quote = ""
    escaped = False
    for index, char in enumerate(text):
        if quote:
            if escaped:
                escaped = False
            elif quote == '"' and char == "\\":
                escaped = True
            elif char == quote:
                quote = ""
            continue
        if char in "\"'":
            quote = char
        elif char in "{[":
            depth += 1
        elif char in "}]" or (char == "," and depth == 1):
            if depth == 1:
                colon = text.find(":", start, index)
                if colon >= 0:
                    spans[text[start:colon].strip().strip("\"'")] = (colon + 1, index)
                start = index + 1
            if char != ",":
                depth -= 1
                if depth == 0:
                    break
    return spans


# Stands for a command substitution in gh arguments (`gh_tokens`): its value is not known here.
SUBSTITUTION = "\x00"
# The repository of a gh command whose arguments cannot be read (`mark_substitutions`).
UNRESOLVED_REPO = "unresolved-case-substitution"
CASE_WORD = re.compile(r"(?<![\w$-])case(?![\w-])")
# What may stand before a `case` that the shell reads as the reserved word (in command position).
CASE_OPENERS = frozenset(";&|(){}!\n")
CASE_KEYWORDS = ("do", "then", "else", "elif", "if", "while", "until", "time")


def unquoted_view(text: str, start: int, end: int) -> str:
    """`text[start:end]` with the quoted characters (and backslash-escaped ones) replaced by `x`, length kept, so
    a `;` or `case` inside quotes is not read as shell syntax. A `$(` inside double quotes ends the masking of that
    quoted string (its command substitution runs; the stricter reading)."""
    out = list(text[start:end])
    quote = ""
    i = start
    while i < end:
        char = text[i]
        if quote == "'":
            if char == "'":
                quote = ""
            else:
                out[i - start] = "x"
        elif char == "\\":
            if i + 1 < end:
                out[i + 1 - start] = "x"
            i += 2
            continue
        elif quote == '"':
            if char == '"':
                quote = ""
            elif text.startswith("$(", i):
                quote = ""  # the substitution inside the quotes is read as unquoted from here on
            else:
                out[i - start] = "x"
        elif char in "'\"":
            quote = char
        i += 1
    return "".join(out)


def runs_case(text: str, start: int, end: int) -> bool:
    """Whether `text[start:end]` (a command substitution's body) has a `case` in command position: at the
    start, or after a control operator, a parenthesis or brace, `!`, a newline or `do`/`then`/`else`/`elif`.
    An argument (`$(printf case)`) or quoted text (`$(printf '; case')`) is not a `case` command."""
    body = unquoted_view(text, start, end)
    for found in CASE_WORD.finditer(body):
        before = found.start()
        while before > 0 and body[before - 1] in " \t":
            before -= 1
        if before == 0 or body[before - 1] in CASE_OPENERS:
            return True
        if keyword_in_command_position(body, before):
            return True
    return False


def keyword_in_command_position(body: str, before: int) -> bool:
    """Whether the word that ends at `before` (blanks skipped) is a reserved word (`if`, `then`, `time`, …) that
    the shell reads in command position itself, so the word after it is in command position too. An argument
    (`printf while case`) is not. Each step looks at most five characters back."""
    while True:
        word_start = before
        while word_start > max(0, before - 5) and not (
            body[word_start - 1].isspace() or body[word_start - 1] in CASE_OPENERS
        ):
            word_start -= 1
        boundary = word_start == 0 or body[word_start - 1].isspace() or body[word_start - 1] in CASE_OPENERS
        if not boundary or body[word_start:before] not in CASE_KEYWORDS:
            return False
        before = word_start
        while before > 0 and body[before - 1] in " \t":
            before -= 1
        if before == 0 or body[before - 1] in CASE_OPENERS:
            return True


def mark_substitutions(text: str) -> str:
    """`text` with each command substitution that the shell runs (`$(…)` or a backquoted command, unquoted or
    in double quotes, not in single quotes) replaced by SUBSTITUTION, so it stays inside its shell word
    (`ffmpeg$(printf '')bundle` is one word) and its own quotes and parentheses do not split the arguments."""
    out: list[str] = []
    index = 0
    double = False
    while index < len(text):
        char = text[index]
        if char == "\\":
            out.append(text[index : index + 2])
            index += 2
        elif char == "'" and not double:
            close = text.find("'", index + 1)
            end = len(text) if close < 0 else close + 1
            out.append(text[index:end])
            index = end
        elif char == '"':
            double = not double
            out.append(char)
            index += 1
        elif text.startswith("$(", index):
            end = substitution_end(text, index + 2)
            if runs_case(text, index + 2, end):
                # A `case` pattern's `)` is not a closing parenthesis, so where the substitution ends is not known:
                # the rest of the command is read as a download from an unknown repository (a finding).
                out.append(f"{SUBSTITUTION} -R {UNRESOLVED_REPO}")
                break
            out.append(SUBSTITUTION)
            index = end
        elif char == "`":
            close = index + 1
            while close < len(text) and text[close] != "`":
                close += 2 if text[close] == "\\" else 1
            out.append(SUBSTITUTION)
            index = close + 1
        else:
            out.append(char)
            index += 1
    return "".join(out)


def gh_tokens(args: str) -> list[str]:
    """Shell words of the gh arguments, quotes kept together, up to a control operator or comment. A command
    substitution stays in its word as SUBSTITUTION (`mark_substitutions`)."""
    text = mark_substitutions(strip_shell(args))
    lexer = shlex.shlex(text, posix=True, punctuation_chars=";&|()")
    lexer.whitespace_split = True
    lexer.commenters = ""  # comments are already gone; a `#` inside a word is literal
    tokens: list[str] = []
    try:
        for token in lexer:
            if token and set(token) <= GH_CONTROL:
                break
            tokens.append(token)
    except ValueError:  # unbalanced quote: fall back to whitespace words
        tokens = [t.strip("\"'") for t in text.split()]
    return tokens


def gh_download_args(args: str) -> tuple[str, str]:
    """The repository (-R) and the release tag (first positional argument) of `gh release download`."""
    tokens = gh_tokens(args)
    repo = ""
    tag = ""
    i = 0
    while i < len(tokens):
        token = tokens[i]
        name, eq, value = token.partition("=")
        if name in GH_VALUE_FLAGS:
            if not eq:
                i += 1
                value = tokens[i] if i < len(tokens) else ""
            if name in ("-R", "--repo"):
                repo = value
        elif token.startswith("-R") and len(token) > 2:
            repo = token[2:]
        elif token and not token.startswith("-") and not tag:
            tag = token
        i += 1
    if SUBSTITUTION in tag:
        tag = ""  # a command substitution can expand to nothing (`$(echo)`), and gh then takes `latest`
    return repo, tag


# The end of a key line that opens a block scalar: `run: |`, `- run: >-`, `key: >+2` (comment removed); group 1 is
# the style (`|` literal, `>` folded), group 2 the indentation indicator, if any.
YAML_BLOCK = re.compile(r":[ \t]+([|>])[-+]?([1-9]?)[-+]?$")


def yaml_indent(line: str) -> int:
    return len(line) - len(line.lstrip(" "))


def yaml_key_column(line: str) -> int:
    """The column of a block mapping key, after any `- ` sequence entries (`  - run: …` -> 4)."""
    column = yaml_indent(line)
    while line[column : column + 1] == "-" and line[column + 1 : column + 2] in (" ", "\t"):
        column += 1
        while line[column : column + 1] in (" ", "\t"):
            column += 1
    return column


def yaml_quote_end(text: str, quote: str, start: int) -> int:
    """The index just past the closing `quote` of a YAML quoted scalar whose content starts at `start`, or -1
    when it does not close in `text` (`\\` escapes in double quotes, `''` is a quote in single quotes)."""
    i = start
    while i < len(text):
        char = text[i]
        if quote == '"' and char == "\\":
            i += 2
            continue
        if char == quote:
            if quote == "'" and text[i + 1 : i + 2] == "'":
                i += 2
                continue
            return i + 1
        i += 1
    return -1


def yaml_rstrip(text: str, quote: str) -> str:
    """`text` without its trailing blanks, but in double quotes a blank escaped by a backslash (`curl\\ `) stays."""
    stripped = text.rstrip(" \t")
    if quote == '"' and len(stripped) < len(text) and (len(stripped) - len(stripped.rstrip("\\"))) % 2 == 1:
        return text[: len(stripped) + 1]
    return stripped


def as_double_quoted(text: str) -> str:
    """Single-quoted YAML content written as double-quoted content (`''` is `'`; `\\` and `"` escaped)."""
    return text.replace("''", "'").replace("\\", "\\\\").replace('"', '\\"')


# The `run` key of a flow-mapping step, bare or quoted, and its colon.
FLOW_RUN_KEY = re.compile(r"""(?:run|"run"|'run')[ \t]*:""")


def flow_run_start(line: str) -> int:
    """Where the value of the `run` key of a flow-mapping step starts (`- {shell: sh, run: "…`), or -1 if the line
    has none. Only the step's own key counts (not one in a nested mapping), bare or quoted (`"run":`); quoted text
    is skipped."""
    brace = flow_item_brace(line)
    if brace < 0 and line.lstrip(" \t").startswith("{"):
        brace = line.index("{")
    if brace < 0:
        return -1
    quote = ""
    previous = "{"  # the last character outside quotes that is not blank
    depth = 1  # open braces and brackets; the step's own keys are at depth 1
    i = brace + 1
    while i < len(line) and depth:
        char = line[i]
        if quote:
            if quote == '"' and char == "\\":
                i += 2
                continue
            if char == quote:
                quote = ""
                previous = char
        elif depth == 1 and previous in "{," and (key := FLOW_RUN_KEY.match(line, i)):
            i = key.end()
            while i < len(line) and line[i] in " \t":
                i += 1
            return i
        elif char in "'\"":
            quote = char
        elif char in "{[":
            depth += 1
            previous = char
        elif char in "}]":
            depth -= 1
            previous = char
        elif not char.isspace():
            previous = char
        i += 1
    return -1


def fold_quoted_run(lines: list[str], index: int, origins: dict[int, list[tuple[int, int]]]) -> int:
    """If `lines[index]` has a `run:` value in quotes that goes on to the next lines, fold it as YAML gives it to
    the shell: onto that line, the other lines left empty (line numbers stay). A line break with the blanks
    around it becomes one space; each empty line becomes a newline (`\\n`); in double quotes a trailing `\\`
    (escaped line break) drops the break itself. A single-quoted value is written double-quoted, so that a
    newline can be kept. Returns the index of the next line to read."""
    line = lines[index]
    key = RUN_KEY.match(line)
    start = key.end() if key else flow_run_start(line)
    if start < 0 or line[start : start + 1] not in ('"', "'"):
        return index + 1
    quote = line[start]
    if yaml_quote_end(line, quote, start + 1) >= 0:
        return index + 1
    first = yaml_rstrip(line, quote)
    if quote == "'":
        first = first[:start] + '"' + as_double_quoted(first[start + 1 :])
    pieces = [first]
    width = len(first)
    following = index + 1
    blanks = 0
    while following < len(lines):
        raw = lines[following].lstrip(" \t")
        if not raw.strip(" \t"):
            blanks += 1
            following += 1
            continue
        closing = yaml_quote_end(raw, quote, 0)
        inside, rest = (raw, "") if closing < 0 else (raw[: closing - 1], raw[closing - 1 :])
        if closing < 0:
            inside = yaml_rstrip(inside, quote)
        content = (as_double_quoted(inside) + ('"' + rest[1:] if rest else "")) if quote == "'" else inside + rest
        tail = pieces[-1]
        escaped = quote == '"' and (len(tail) - len(tail.rstrip("\\"))) % 2 == 1
        if escaped:
            pieces[-1] = tail[:-1]
            width -= 1
        separator = "\\n" * blanks if blanks else ("" if escaped else " ")
        blanks = 0
        width += len(separator)
        origins.setdefault(index + 1, [(0, index + 1)]).append((width, following + 1))
        pieces.extend((separator, content))
        width += len(content)
        lines[following] = ""
        following += 1
        if closing >= 0:
            break
    lines[index] = "".join(pieces)
    return following


def fold_yaml_blocks(text: str) -> tuple[str, dict[int, list[tuple[int, int]]]]:
    """`text` (YAML) with each folded block scalar (`run: >-`) folded as YAML gives it to the shell: a run of
    lines at the block's indentation becomes one line (joined by spaces, on the run's first line; the others
    are left empty, so line numbers stay). Blank and more-indented lines keep their newlines, as in YAML.
    The block's indentation is its indentation indicator (`>2-`: the key's column plus 2) or else that of its
    first non-blank line. Literal (`|`) blocks are not changed, and their content is not read as YAML (a
    `: >-` inside one is shell text): their lines are already the shell's lines. One linear pass.

    Also returned: for each joined line (by 1-based number), where each original line starts in it, as
    (column, line number) pairs, so a finding names the line its text came from."""
    lines = text.split("\n")
    origins: dict[int, list[tuple[int, int]]] = {}
    index = 0
    while index < len(lines):
        line = lines[index]
        index += 1
        block = YAML_BLOCK.search(yaml_key(line))
        if block is None:
            index = fold_quoted_run(lines, index - 1, origins)
            continue
        key_indent = yaml_key_column(line)  # the block ends at a line not indented past its key (a sibling key)
        folded = block.group(1) == ">"
        base = key_indent + int(block.group(2)) if block.group(2) else -1
        target = -1  # the line that the current run of lines is folded into
        pieces: list[str] = []  # the run's text, joined once when the run ends (linear)
        width = 0
        while index < len(lines) and (not lines[index].strip() or yaml_indent(lines[index]) > key_indent):
            content = lines[index]
            if folded and content.strip():
                base = yaml_indent(content) if base < 0 else base
            if folded and content.strip() and yaml_indent(content) == base:
                if target >= 0:
                    width += 1
                    origins.setdefault(target + 1, [(0, target + 1)]).append((width, index + 1))
                    pieces.extend((" ", content.strip()))
                    width += len(content.strip())
                    lines[index] = ""
                else:
                    target, pieces, width = index, [content], len(content)
            elif target >= 0:  # a blank or more-indented line keeps its newline
                lines[target] = "".join(pieces)
                target = -1
            index += 1
        if target >= 0:
            lines[target] = "".join(pieces)
    return "\n".join(lines), origins


def logical_lines(
    text: str, origins: dict[int, list[tuple[int, int]]] | None = None
) -> list[tuple[int, str, list[tuple[int, int]]]]:
    """Lines with shell continuations (a trailing backslash) joined, numbered by their first line, each with
    where its original lines start in it, as (column, line number) pairs (see `line_at`). `origins` are the
    origins of lines that were already joined (`fold_yaml_blocks`)."""
    joined: list[tuple[int, str, list[tuple[int, int]]]] = []
    start = 0
    parts: list[str] = []
    starts: list[tuple[int, int]] = []
    width = 0
    for lineno, line in enumerate(text.splitlines(), start=1):
        if not parts:
            start = lineno
            starts = []
            width = 0
        for column, origin in (origins or {}).get(lineno, [(0, lineno)]):
            starts.append((width + column, origin))
        # Only the backslash-newline pair is removed, as the shell does (`lat\` + `est` is `latest`).
        if line.endswith("\\") and not line.endswith("\\\\"):
            parts.append(line[:-1])
            width += len(line) - 1
            continue
        parts.append(line)
        joined.append((start, "".join(parts), starts))
        parts = []
    if parts:
        joined.append((start, "".join(parts), starts))
    return joined


def line_at(starts: list[tuple[int, int]], column: int) -> int:
    """The original line number of `column` in a logical line (`logical_lines`); a binary search on `starts`,
    which is sorted by column."""
    index = bisect.bisect_right(starts, (column, sys.maxsize)) - 1
    return starts[max(index, 0)][1]


def describe_repo(repo: str, configured: str | None) -> str:
    if repo in FFMPEG_REPO_VARS:
        return f"{repo} (= {configured if configured is not None else 'not set in ' + FFMPEG_ENV})"
    return repo or "the current repository (no -R)"


def github_url_checked_or_source(host: str, url_path: str) -> bool:
    """A GitHub URL that RELEASE_URL already checks (a release) or that fetches source code.

    Source code is a repository archive (`/archive/`, codeload.github.com) or a git clone (`.git`).
    Everything else on GitHub (raw files, other paths) can carry a prebuilt build and is checked here.
    """
    lower = url_path.lower()
    if host == "codeload.github.com" or "/archive/" in lower or lower.rstrip("/").endswith(".git"):
        return True
    return host == "github.com" and "/releases/" in lower


def is_makefile(name: str) -> bool:
    """A make-format file: `Makefile`, `GNUmakefile` or `*.mk` (lower-case base name)."""
    return name in ("makefile", "gnumakefile") or name.endswith(".mk")


def names_ffmpeg(view: str, source: list[int], segments: list[tuple[int, int]]) -> list[tuple[int, int, bool]]:
    """Each segment with whether its own words name FFmpeg (not a command nested in it: the outer curl of
    `curl "$(curl …ffmpeg…)" https://x/health` downloads health). `view` is the line as the shell gets it
    (`decoded_line`) and `source` maps its indexes to the line's, in which the segments are given. Counted by
    bisecting the line positions where an `ffmpeg` of the view starts (case-insensitive, no lower-cased copy
    whose indexes could shift); a word starts inside a segment only if it is in it, as segments end at a
    separator.
    """
    found = [source[m.start()] for m in re.finditer("ffmpeg", view, re.IGNORECASE)]

    def count(start: int, end: int) -> int:
        return max(0, bisect.bisect_left(found, end) - bisect.bisect_left(found, start))

    # Segments nest or follow one another (command_segments); a stack sweep finds each one's parent.
    order = sorted(range(len(segments)), key=lambda k: (segments[k][0], -segments[k][1]))
    own = [count(start, end) for start, end in segments]
    stack: list[int] = []
    for k in order:
        start, end = segments[k]
        while stack and segments[stack[-1]][1] <= start:
            stack.pop()
        if stack:
            own[stack[-1]] -= count(start, end)
        stack.append(k)
    return [(start, end, own[k] > 0) for k, (start, end) in enumerate(segments)]


def enclosing_flags(starts: list[int], segments: list[tuple[int, int, bool]]) -> dict[int, bool]:
    """For each start (ascending) inside a segment: whether that segment or one enclosing it is flagged.

    Command segments nest (a substitution inside a command) or follow each one another, so one sweep with a
    stack answers every start: linear in starts plus segments, however deep the nesting.
    """
    ordered = sorted(segments, key=lambda seg: (seg[0], -seg[1]))
    result: dict[int, bool] = {}
    stack: list[tuple[int, bool]] = []  # (end, flagged here or in an enclosing segment)
    k = 0
    for pos in starts:
        while k < len(ordered) and ordered[k][0] <= pos:
            start, end, flag = ordered[k]
            k += 1
            while stack and stack[-1][0] <= start:
                stack.pop()
            stack.append((end, flag or (stack[-1][1] if stack else False)))
        while stack and stack[-1][0] <= pos:
            stack.pop()
        if stack:
            result[pos] = stack[-1][1]
    return result


def check_ffmpeg_source(path: str, text: str, configured: str | None) -> list[Finding]:
    findings: list[Finding] = []
    name = path.rsplit("/", 1)[-1].lower()
    script = name.endswith(SCRIPT_SUFFIXES) or name == "dockerfile" or is_makefile(name)
    path_names_ffmpeg = "ffmpeg" in path.lower()
    origins: dict[int, list[tuple[int, int]]] = {}
    if name.endswith((".yml", ".yaml")):
        text, origins = fold_yaml_blocks(text)
    for _, raw, starts in logical_lines(text, origins):
        # In scripts and config files a comment is not run, so it is not a download; a redirection target is
        # kept, because it can run one (`>"$(curl …)"`).
        line = strip_comments(raw) if script else raw
        # A YAML `run` value is read as YAML gives it to the shell (`"\\x63url https:\\/\\/…"` is `curl https://…`):
        # URLs and FFmpeg names are searched in that view, and their positions mapped back to the line.
        view, source = decoded_line(line)
        line_names_ffmpeg = path_names_ffmpeg or "ffmpeg" in view.lower()
        # Each shell reading is checked on its own and the findings are merged: one reading's nested command
        # must not hide a download that the other reading sees (SHELL_READINGS).
        # The gh downloads are found once per line; their arguments are read per shell reading (in sh, `&>` is
        # `&` then `>`, so a tag after it is not gh's).
        gh_findings: dict[bool, list[Finding]] = {bash: [] for bash in SHELL_READINGS}
        # Every `gh release download` on the line is checked (`a && b` runs both).
        # A quoted gh command can still run (`bash -c '…'`, a quoted YAML `run:`), so it is checked; only
        # quoted text printed by echo or printf (`echo 'gh release download done'`) is skipped.
        # They are searched in the decoded view too (`"\\x67h release download …"` runs gh).
        words = command_words(view)
        # The command name is searched as the shell joins it (`"gh"`, `'gh'`, `g\\h` run gh), and each match
        # is mapped back to the view.
        joined, joined_source = shell_unquoted(view) if line_names_ffmpeg else ("", [])
        downloads = [(joined_source[m.start()], joined_source[m.end() - 1] + 1) for m in GH_DOWNLOAD.finditer(joined)]
        printed = printed_at(words, [start for start, _ in downloads])
        for index, (dl_start, dl_end) in enumerate(downloads):
            # A gh command's arguments end at the next `gh release download` at the latest, so every part of
            # the line is read once (linear in the number of commands, not quadratic).
            end = downloads[index + 1][0] if index + 1 < len(downloads) else len(view)
            # The arguments start after the whole shell word (`release "download" …`: after its closing quote; a
            # backslash-newline continuation ends the word and joins the next line).
            while dl_end < len(view) and not view[dl_end].isspace() and view[dl_end] not in ";&|()<>":
                if view[dl_end] == "\\" and view[dl_end + 1 : dl_end + 2] in ("\n", ""):
                    break
                dl_end += 1 + (view[dl_end] == "\\")
            end = max(end, dl_end)
            # A decoded newline ends the command, unless it is quoted or escaped (part of an argument).
            args = drop_continuations(view[dl_end : command_line_end(view, dl_end, end)])
            quoted = words[dl_start:dl_end] != view[dl_start:dl_end]
            if quoted and printed[index]:
                continue
            lineno = line_at(starts, source[dl_start])  # the line of the gh command word
            for bash in SHELL_READINGS:
                repo, tag = gh_download_args(args if bash else args.replace("&>", "& >"))
                if not ffmpeg_repo_ok(repo, configured):
                    shown = describe_repo(repo, configured)
                    gh_findings[bash].append(
                        Finding("R5.11", path, f"FFmpeg downloaded from {shown}, not {FFMPEG_HOME}", lineno)
                    )
                if not tag or tag.lower() == "latest":
                    gh_findings[bash].append(
                        Finding("R5.11", path, "FFmpeg release without a pinned tag (gh falls back to latest)", lineno)
                    )
        merged: Counter[Finding] = Counter()
        for bash in SHELL_READINGS:
            line_findings: list[Finding] = []
            # The curl/wget commands of the line; a URL inside one belongs to that download only.
            fetches = command_segments(line, FETCH_TOOLS, makefile=is_makefile(name), bash=bash) if script else []
            fetch_names = names_ffmpeg(view, source, fetches)
            releases = list(RELEASE_URL.finditer(view))
            release_in_fetch = enclosing_flags([source[m.start()] for m in releases], fetch_names)
            for m in releases:
                repo, kind, rest = m.group(1), m.group(2), m.group(3)
                # An FFmpeg download: the URL or the file (e.g. fetch-ffmpeg.sh) names FFmpeg, or the download
                # command it is in does (`curl …/health.tgz && ffmpeg -version` is not one); outside a curl/wget
                # command (an assignment, a document), the line does.
                in_fetch = release_in_fetch.get(source[m.start()])
                context = line_names_ffmpeg if in_fetch is None else path_names_ffmpeg or in_fetch
                if not context and "ffmpeg" not in (repo + rest).lower():
                    continue
                lineno = line_at(starts, source[m.start()])  # the line of the URL
                if kind == "latest" or "/latest/" in rest:
                    line_findings.append(Finding("R5.11", path, "FFmpeg release pinned to `latest`", lineno))
                elif not ffmpeg_repo_ok(repo, configured):
                    shown = describe_repo(repo, configured)
                    line_findings.append(
                        Finding("R5.11", path, f"FFmpeg downloaded from {shown}, not {FFMPEG_HOME}", lineno)
                    )
            if fetches:
                # A URL inside a curl/wget command is an FFmpeg download when the file or that command names FFmpeg
                # (not another command: `curl …/health && curl -o ffmpeg.tar.xz …` flags only the second URL). A URL
                # elsewhere on the line (`URL=…; curl "$URL"`) counts when it, the file or any download names FFmpeg.
                # The line is read once, however many URLs or nested commands it has.
                urls = list(ANY_URL.finditer(view))
                url_in_fetch = enclosing_flags([source[m.start()] for m in urls], fetch_names)
                any_fetch_names_ffmpeg = any(names for _, _, names in fetch_names)
                for m in urls:
                    host = m.group(1).lower()
                    url_path = m.group(2)
                    if host in FFMPEG_SOURCE_HOSTS or (
                        host in GITHUB_HOSTS and github_url_checked_or_source(host, url_path)
                    ):
                        continue
                    if source[m.start()] in url_in_fetch:
                        ffmpeg = path_names_ffmpeg or url_in_fetch[source[m.start()]]
                    else:
                        ffmpeg = path_names_ffmpeg or any_fetch_names_ffmpeg or "ffmpeg" in m.group(0).lower()
                    if ffmpeg:
                        lineno = line_at(starts, source[m.start()])  # the line of the URL
                        line_findings.append(
                            Finding("R5.11", path, f"FFmpeg downloaded from {host}, not {FFMPEG_HOME}", lineno)
                        )
            merged |= Counter(line_findings)  # the larger count of each finding
        gh_merged: Counter[Finding] = Counter()
        for found in gh_findings.values():
            gh_merged |= Counter(found)  # a finding in either reading, counted once
        merged += gh_merged
        for finding, count in merged.items():
            findings.extend([finding] * count)
    return findings


def conda_position(line: str, makefile: bool) -> int:
    """Where the conda command of a flagged line starts: the first simple command run by a conda tool, else the
    first conda pattern in the decoded run value, else the setup action, else the line's start."""
    # With `first`, each reading stops at its earliest command word (left to right, so an outer command comes
    # before the commands nested in it); the earlier of the two readings is taken.
    starts = [
        start
        for bash in SHELL_READINGS
        for start, _ in command_segments(line, CONDA_TOOLS, True, makefile, first=True, bash=bash)
    ]
    if starts:
        return min(starts)
    decoded, source = decoded_line(line)
    view, joined = joined_continuations(decoded)  # searched as `check_conda` does: continued lines joined
    found = CONDA_CMD.search(view)
    if found:
        return source[joined[found.start()]]
    action = CONDA_ACTION.search(line)
    return action.start() if action else 0


def check_conda(path: str, text: str) -> list[Finding]:
    name = path.rsplit("/", 1)[-1].lower()
    makefile = is_makefile(name)
    findings: list[Finding] = []
    origins: dict[int, list[tuple[int, int]]] = {}
    if name.endswith((".yml", ".yaml")):
        text, origins = fold_yaml_blocks(text)  # `run: >-` lines reach the shell joined
    for _, raw, starts in logical_lines(text, origins):
        # A comment (`# Previously: conda install numpy`) does not run; quoted text and redirection targets
        # (which can run a substitution) are kept (the stricter reading).
        line = strip_comments(raw)
        # The pattern is searched in the run value as the shell gets it (decoded, comments blanked, lines joined).
        view = drop_continuations(decoded_line(line)[0])
        if CONDA_CMD.search(view) or runs_command(line, CONDA_TOOLS, True, makefile) or CONDA_ACTION.search(line):
            lineno = line_at(starts, conda_position(line, makefile))
            findings.append(Finding("R5.6", path, "conda/mamba is never used", lineno))
    return findings


def self_hosted_x64(value: str) -> bool:
    """A self-hosted runner label list such as `[self-hosted, Linux, X64, cfa4-ubuntu-26-04]`."""
    if not (value.startswith("[") and value.endswith("]")):
        return False
    labels = {label.strip().strip("\"'").lower() for label in value[1:-1].split(",")}
    return {"self-hosted", "linux", "x64"} <= labels and not labels & {"arm", "arm64", "windows", "macos"}


def block_labels(lines: list[str], start: int) -> list[str] | None:
    """Labels of a `runs-on:` whose value is on the following, more indented lines.

    Covers a block list (`- self-hosted`) and the mapping form (`labels: [..]` or a block list under
    `labels:`). Returns None when no label can be read (for example `group:` only).
    """
    first = lines[start]
    indent = len(first) - len(first.lstrip())
    labels: list[str] = []
    for raw in lines[start + 1 :]:
        code = raw.split("#", 1)[0]
        if not code.strip():
            continue
        item = code.strip()
        depth = len(code) - len(code.lstrip())
        # YAML allows a block list at the key's own indentation (`runs-on:` then `- label`).
        if depth < indent or (depth == indent and not item.startswith("- ")):
            break
        if item.startswith("labels:"):
            value = item[len("labels:") :].strip()
            if value.startswith("["):
                labels.extend(v.strip().strip("\"'") for v in value.strip("[]").split(","))
            elif value:
                labels.append(value.strip("\"'"))
        elif item.startswith("- "):
            labels.append(item[2:].strip().strip("\"'"))
    labels = [label for label in labels if label]
    return labels or None


def runner_ok(value: str) -> bool:
    return value.startswith("ubuntu-") or value.startswith("${{") or self_hosted_x64(value)


def job_of_lines(lines: list[str]) -> list[int]:
    """For each line, the index of the job under `jobs:` it belongs to (-1 outside every job)."""
    jobs: list[int] = []
    current = -1
    count = 0
    in_jobs = False
    job_indent: int | None = None
    for raw in lines:
        code = raw.split("#", 1)[0].rstrip()
        if code.strip():
            indent = len(code) - len(code.lstrip())
            if indent == 0:
                in_jobs = code == "jobs:"
                current = -1
                job_indent = None
            elif in_jobs:
                if job_indent is None:
                    job_indent = indent
                if indent == job_indent:
                    current = count
                    count += 1
        jobs.append(current if in_jobs else -1)
    return jobs


def block_scalar_lines(lines: list[str]) -> list[bool]:
    """For each line, whether it is text inside a block scalar (`run: |`, `key: >`), not YAML structure."""
    inside: list[bool] = []
    scalar_indent: int | None = None  # indentation of the key whose block scalar we are in
    for raw in lines:
        code = raw.split("#", 1)[0]
        in_scalar = False
        if code.strip():
            indent = len(code) - len(code.lstrip())
            if scalar_indent is not None and indent > scalar_indent:
                in_scalar = True
            else:
                scalar_indent = None
                yaml_key = YAML_KEY.match(code)
                if yaml_key and (yaml_key.group(2) or "").startswith(("|", ">")):
                    scalar_indent = indent
        inside.append(in_scalar)
    return inside


def check_workflow(path: str, text: str) -> list[Finding]:
    findings: list[Finding] = []
    lines = text.splitlines()
    jobs = job_of_lines(lines)
    scalars = block_scalar_lines(lines)
    # The matrix keys a job's `runs-on` names are runners in that job only (heredoc text names none). Each
    # `runs-on` that names a matrix key is kept whole (an inline value, or a block list as `[a, b]`), and once
    # the job's matrix values are known every reference in it is filled in together, so that the runner checked
    # is the one the values make (`ubuntu-${{ matrix.r }}-${{ matrix.a }}`). `os` is a runner on its own even if
    # `runs-on` does not name it.
    runner_keys: dict[int, set[str]] = {}
    runner_templates: dict[int, list[tuple[int, str]]] = {}
    for index, (job, line, in_scalar) in enumerate(zip(jobs, lines, scalars, strict=True)):
        code = line.split("#", 1)[0]
        runs_on = None if in_scalar else RUNS_ON.match(code)
        template = None
        if runs_on and runs_on.group(1).strip():
            template = runs_on.group(1).strip().strip("\"'")
        elif not in_scalar and RUNS_ON_BLOCK.match(code):
            labels = block_labels(lines, index)
            if labels:
                template = labels[0] if len(labels) == 1 else "[" + ", ".join(labels) + "]"
        if template and RUNS_ON_MATRIX.search(template):
            runner_keys.setdefault(job, set()).update(m.group(1) for m in RUNS_ON_MATRIX.finditer(template))
            runner_templates.setdefault(job, []).append((index + 1, template))
    matrix_values: dict[int, dict[str, list[tuple[str, int]]]] = {}
    matchers: dict[int, re.Pattern[str]] = {}
    matrix_indent: int | None = None  # indentation of the enclosing `strategy.matrix:` key, if inside one
    parents: list[tuple[int, str]] = []  # (indentation, key) of the enclosing mapping keys
    for lineno, line in enumerate(lines, start=1):
        job = jobs[lineno - 1]
        if job not in matchers:
            keys = sorted({"os"} | runner_keys.get(job, set()))
            matchers[job] = re.compile(r"^\s*(?:-\s*)?(" + "|".join(re.escape(k) for k in keys) + r"):\s*(.*)$")
        matrix_key = matchers[job]
        code = line.split("#", 1)[0]
        # Only keys under `strategy.matrix` are matrix values (not `env.runner`, nor text in a `run: |`).
        in_scalar = scalars[lineno - 1]
        if code.strip() and not in_scalar:
            indent = len(code) - len(code.lstrip())
            if matrix_indent is not None and indent <= matrix_indent:
                matrix_indent = None
            while parents and parents[-1][0] >= indent:
                parents.pop()
            yaml_key = YAML_KEY.match(code)
            if yaml_key:
                name, rest = yaml_key.group(1), yaml_key.group(2) or ""
                if name == "matrix" and not rest and parents and parents[-1][1] == "strategy":
                    matrix_indent = indent
                parents.append((indent, name))
        # A `runs-on:` inside a block scalar (`run: |` heredoc text) is not a runner setting.
        runs_on = None if in_scalar else RUNS_ON.match(code)
        if runs_on and runs_on.group(1).strip():
            value = runs_on.group(1).strip().strip("\"'")
            if not runner_ok(value):
                findings.append(Finding("R5.1", path, f"runner `{value}` is not an Ubuntu x86_64 runner", lineno))
        elif not in_scalar and RUNS_ON_BLOCK.match(code):
            labels = block_labels(lines, lineno - 1)
            value = "[" + ", ".join(labels) + "]" if labels else ""
            ok = labels is not None and ((len(labels) == 1 and runner_ok(labels[0])) or self_hosted_x64(value))
            if not ok:
                shown = value or "(no readable label)"
                findings.append(Finding("R5.1", path, f"runner `{shown}` is not an Ubuntu x86_64 runner", lineno))
        matrix = matrix_key.match(code) if matrix_indent is not None and not in_scalar else None
        if matrix and not RUNS_ON.match(code):
            key, raw = matrix.group(1), matrix.group(2).strip()
            if raw:
                values = [v.strip().strip("\"'") for v in raw.strip("[]").split(",")]
            else:
                values = block_labels(lines, lineno - 1) or []
            if key in runner_keys.get(job, set()):
                known = matrix_values.setdefault(job, {}).setdefault(key, [])
                known.extend((value, lineno) for value in values if value)
            else:
                for value in values:
                    if value and not matrix_runner_ok(value):
                        message = f"matrix {key} `{value}` is not an Ubuntu x86_64 runner"
                        findings.append(Finding("R5.1", path, message, lineno))
        foreign = FOREIGN_TARGET.search(code)
        if foreign:
            findings.append(Finding("R5.1", path, f"`{foreign.group(0)}` is not the Linux x86_64 target", lineno))
    for job, templates in runner_templates.items():
        for lineno, template in templates:
            findings.extend(check_matrix_runner(path, template, lineno, matrix_values.get(job, {})))
    return findings


MATRIX_COMBINATIONS_MAX = 4096


def matrix_runner_ok(runner: str) -> bool:
    """A runner made from matrix values: an `ubuntu-` label, or a self-hosted Linux x64 label list."""
    if FOREIGN_TARGET.search(runner):
        return False
    return self_hosted_x64(runner) if runner.startswith("[") else runner.startswith("ubuntu-")


def fill_matrix(template: str, chosen: dict[str, str]) -> str:
    """`template` with each `${{ matrix.key }}` replaced by the chosen value of that key."""

    def value(used: re.Match[str]) -> str:
        return chosen.get(used.group(1), used.group(0))

    return RUNS_ON_MATRIX.sub(value, template)


def check_matrix_runner(
    path: str, template: str, lineno: int, values: dict[str, list[tuple[str, int]]]
) -> list[Finding]:
    """Fill every matrix reference of one `runs-on` together and check each runner that makes.

    A key with no readable value (`fromJSON`, `include` only) leaves the runner unknown, and it is not checked.
    The number of combinations is bounded; past the bound the rest are not checked.
    """
    keys = list(dict.fromkeys(m.group(1) for m in RUNS_ON_MATRIX.finditer(template)))
    if not keys or any(not values.get(key) for key in keys):
        return []
    choices = [list(dict.fromkeys(values[key])) for key in keys]
    for combination in itertools.islice(itertools.product(*choices), MATRIX_COMBINATIONS_MAX):
        chosen = {key: value for key, (value, _) in zip(keys, combination, strict=True)}
        runner = fill_matrix(template, chosen)
        if not matrix_runner_ok(runner):
            named = ", ".join(f"{key} `{value}`" for key, value in chosen.items())
            line = max(at for _, at in combination)
            message = f"matrix {named} makes runner `{runner}`, not an Ubuntu x86_64 runner"
            return [Finding("R5.1", path, message, line if line else lineno)]
    return []


def run(root: Path) -> list[Finding]:
    allow = load_allow(root)
    configured = configured_ffmpeg_repo(root)
    findings: list[Finding] = []
    for path in tracked_files(root):
        name = path.rsplit("/", 1)[-1]
        lower = name.lower()
        size = regular_file_size(root, path) or 0
        if size > MAX_BYTES:
            findings.append(Finding("R6.4", path, f"{size} bytes, more than {MAX_BYTES} (5 MiB)"))
        if lower.endswith(FONT_SUFFIXES):
            findings.append(Finding("R4.5", path, "font files live in the external font directory (CFA4_FONTS_DIR)"))
        if lower in CONDA_FILES:
            findings.append(Finding("R5.6", path, "conda environment file"))
        if not (lower.endswith(TEXT_SUFFIXES) or lower == "dockerfile" or is_makefile(lower)):
            continue
        text = read_text(root, path)
        if text is None:
            continue
        findings.extend(check_ffmpeg_source(path, text, configured))
        if lower.endswith(SCRIPT_SUFFIXES) or lower == "dockerfile" or is_makefile(lower):
            findings.extend(check_conda(path, text))
        if path.startswith(".github/workflows/") and lower.endswith((".yml", ".yaml")):
            findings.extend(check_workflow(path, text))
    return [f for f in findings if not allowed(allow, f.rule, f.path)]


def main(argv: list[str]) -> int:
    if len(argv) > 2:
        print(__doc__, file=sys.stderr)
        return 2
    root = Path(argv[1]) if len(argv) == 2 else Path(".")
    try:
        findings = run(root)
    except (ValueError, OSError, subprocess.CalledProcessError) as err:
        print(f"rules_guard: {err}", file=sys.stderr)
        return 2
    for finding in findings:
        print(finding)
    if findings:
        print(
            f"rules_guard: {len(findings)} finding(s); exceptions go to {ALLOW_FILE} (AGENTS.md R4.5, R5.1, R5.6, R5.11, R6.4)",
            file=sys.stderr,
        )
        return 1
    print("rules_guard: OK (R5.11, R4.5, R5.6, R5.1, R6.4)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
