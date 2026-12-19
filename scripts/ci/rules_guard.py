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
GH_DOWNLOAD = re.compile(r"\bgh\s+release\s+download\b")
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
    `$(…)` has its own quote state (`"$(echo " #tag")"`: the `#` is quoted inside the substitution)."""
    out = list(text)
    quote = ""
    # The quote state and the open parentheses outside each `$(` that is still open.
    frames: list[tuple[str, int]] = []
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
        elif char == "$" and text.startswith("$(", i) and len(frames) < MAX_NESTING:
            frames.append((quote, parens))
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
            elif frames:
                quote, parens = frames.pop()
        elif char == "#" and (i == 0 or (i - 1 != escaped and (text[i - 1].isspace() or text[i - 1] in ";&|()<>"))):
            stop = text.find("\n", i)
            stop = n if stop < 0 else stop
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


def shell_unquoted(text: str) -> tuple[str, list[int]]:
    """`text` with its quote characters and escaping backslashes removed, as the shell joins a word
    (`"gh"`, `'gh'` and `g\\h` are all `gh`), and for each kept character its index in `text`."""
    kept: list[str] = []
    source: list[int] = []
    quote = ""
    i = 0
    n = len(text)
    while i < n:
        char = text[i]
        if char == "\\" and quote != "'" and i + 1 < n:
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
            i = n if end < 0 else end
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
    dialects: tuple[bool, ...] = (True,),
) -> bool:
    """Whether one of `tools` is the command word of a simple command on the line (see command_segments), in any
    of the shell dialects (`True` = bash, `False` = POSIX sh)."""
    return any(command_segments(line, tools, needs_argument, makefile, first=True, bash=bash) for bash in dialects)


WORKFLOW_SHELL = re.compile(r"""^(\s*(?:-\s+)?)["']?shell["']?:\s*["']?([^\s"'{]+)""")


def shell_kind(command: str) -> tuple[bool, ...]:
    """The dialect of a shell named by a shebang word or a workflow `shell:` value."""
    word = command.rsplit("/", 1)[-1].lower()
    if word in ("bash", "zsh"):
        return (True,)
    if word in ("sh", "dash", "ash"):
        return (False,)
    return (True, False)


def yaml_indent(line: str) -> int:
    return len(line) - len(line.lstrip(" "))


def yaml_content(line: str) -> bool:
    stripped = line.strip()
    return bool(stripped) and not stripped.startswith("#")


def yaml_parent(lines: list[str], index: int, below: int) -> int:
    """The nearest line above `index` that holds content indented less than `below` columns (-1: none)."""
    for back in range(index - 1, -1, -1):
        if yaml_content(lines[back]) and yaml_indent(lines[back]) < below:
            return back
    return -1


def yaml_span(lines: list[str], index: int) -> range:
    """1-based line numbers of the block that starts at `index`: until content not indented past it."""
    column = yaml_indent(lines[index])
    end = index + 1
    while end < len(lines) and not (yaml_content(lines[end]) and yaml_indent(lines[end]) <= column):
        end += 1
    return range(index + 1, end + 1)


# The end of a key line that opens a block scalar: `key: |`, `- run: >-`, `run: |2` (comment already removed).
YAML_BLOCK_INDICATOR = re.compile(r":[ \t]+[|>][-+0-9]*$")


def yaml_key(line: str) -> str:
    """A YAML line without its trailing comment and surrounding spaces (`defaults:  # x` -> `defaults:`)."""
    for index, char in enumerate(line):
        if char == "#" and (index == 0 or line[index - 1] in " \t"):
            return line[:index].strip()
    return line.strip()


def yaml_block_lines(lines: list[str]) -> set[int]:
    """Indexes of the lines inside YAML block scalars (`run: |` bodies): their text is a value, not keys."""
    inside: set[int] = set()
    index = 0
    while index < len(lines):
        line = lines[index]
        if YAML_BLOCK_INDICATOR.search(yaml_key(line)):
            stripped = line.lstrip(" ")
            key_col = yaml_indent(line) + (len(stripped) - len(stripped.lstrip("- ")))
            index += 1
            while index < len(lines) and (not lines[index].strip() or yaml_indent(lines[index]) > key_col):
                inside.add(index)
                index += 1
            continue
        index += 1
    return inside


def item_key_column(line: str) -> int:
    """The column of the first key of a YAML list item: `  -   shell: bash` -> 6."""
    stripped = line.lstrip(" ")
    return yaml_indent(line) + 1 + (len(stripped) - 1 - len(stripped[1:].lstrip(" ")))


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


def flow_keys(text: str) -> dict[str, str]:
    """The top-level keys of a YAML flow mapping and their values; quoted scalars lose their quotes."""
    text = text.strip()
    return {key: text[a:b].strip().strip("\"'") for key, (a, b) in flow_spans(text).items()}


def flow_shell(value: str) -> tuple[bool, ...]:
    """The dialect of a workflow `shell:` value: its command name decides (`bash -e {0}` is bash)."""
    words = value.split()
    return shell_kind(words[0] if words else "")


def workflow_dialects(text: str) -> tuple[tuple[bool, ...], dict[int, tuple[bool, ...]]]:
    """A workflow's default dialect and, per line, the dialect that GitHub Actions picks for its `run:` steps.

    Precedence, as in Actions: a step's own `shell:` (the `- ` list item whose keys sit in the column of the first
    key after its dash, however many spaces follow the dash; until the next line not indented past the dash), then its job's `defaults: run: shell:`, then the
    top-level `defaults`, then sh for a job with a `container:`, else bash. Block and flow forms
    (`- {run: x, shell: sh}`, `defaults: {run: {shell: sh}}`) count the same; a `shell:` key anywhere else
    (`env:`, `with:`) is not a shell setting. Text inside block scalars (`run: |` bodies) is never read as a key,
    and trailing comments after keys are ignored.
    """
    lines = text.splitlines()
    blocks = yaml_block_lines(lines)
    default: tuple[bool, ...] = (True,)
    workflow_default = False
    container_scopes: list[range] = []
    job_scopes: list[tuple[range, tuple[bool, ...]]] = []
    step_scopes: list[tuple[range, tuple[bool, ...]]] = []

    def scope_of(defaults: int, kind: tuple[bool, ...]) -> None:
        """A `defaults: run: shell:` setting on line `defaults`: the job that holds it, or the whole workflow."""
        nonlocal default, workflow_default
        owner = yaml_parent(lines, defaults, yaml_indent(lines[defaults]))
        if owner < 0:
            default = kind
            workflow_default = True
        else:
            job_scopes.append((yaml_span(lines, owner), kind))

    for index, line in enumerate(lines):
        if index in blocks:
            continue
        key = yaml_key(line)
        stripped = key.lstrip("- ").rstrip()
        # Flow mappings: `- {run: x, shell: sh}`, `defaults: {run: {shell: sh}}`, `run: {shell: sh}`.
        brace = flow_item_brace(key)
        item = index if brace >= 0 else -1
        if brace < 0 and key.startswith("{"):
            previous = next((back for back in range(index - 1, -1, -1) if yaml_content(lines[back])), -1)
            if previous >= 0 and yaml_key(lines[previous]) == "-":
                item = previous  # `-` alone, then `{…}` on the next line: the same step
        if item >= 0:
            shell = flow_keys(key[max(brace, 0) :]).get("shell")
            if shell:
                step_scopes.append((yaml_span(lines, item), flow_shell(shell)))
            continue
        if stripped.startswith("defaults:") and stripped[len("defaults:") :].strip().startswith("{"):
            shell = flow_keys(flow_keys(stripped[len("defaults:") :]).get("run", "")).get("shell")
            if shell:
                scope_of(index, flow_shell(shell))
            continue
        if stripped.startswith("run:") and stripped[len("run:") :].strip().startswith("{"):
            shell = flow_keys(stripped[len("run:") :]).get("shell")
            defaults = yaml_parent(lines, index, yaml_indent(line))
            if shell and defaults >= 0 and yaml_key(lines[defaults]) == "defaults:":
                scope_of(defaults, flow_shell(shell))
            continue
        if key.startswith("container:") and yaml_indent(line) > 0:
            job = yaml_parent(lines, index, yaml_indent(line))
            jobs = yaml_parent(lines, job, yaml_indent(lines[job])) if job >= 0 else -1
            if jobs >= 0 and yaml_key(lines[jobs]) == "jobs:" and yaml_indent(lines[jobs]) == 0:
                container_scopes.append(yaml_span(lines, job))
            continue
        match = WORKFLOW_SHELL.match(line)
        if not match:
            continue
        kind = shell_kind(match.group(2))
        key_col = len(match.group(1))
        parent = yaml_parent(lines, index, key_col) if not match.group(1).strip() else index
        if parent >= 0 and lines[parent].lstrip(" ").startswith("- ") and item_key_column(lines[parent]) == key_col:
            step_scopes.append((yaml_span(lines, parent), kind))
            continue
        # `shell:` under `run:` under `defaults:`: the block that holds `defaults` is its scope. A `shell:` key
        # anywhere else (`env:`, `with:`) is not a shell setting.
        run = parent
        defaults = yaml_parent(lines, run, yaml_indent(lines[run])) if run >= 0 else -1
        if run >= 0 and defaults >= 0 and yaml_key(lines[run]) == "run:" and yaml_key(lines[defaults]) == "defaults:":
            scope_of(defaults, kind)
    per_line: dict[int, tuple[bool, ...]] = {}
    if not workflow_default:
        for span in container_scopes:
            for lineno in span:
                per_line[lineno] = (False,)
    for span, kind in job_scopes + step_scopes:
        for lineno in span:
            per_line[lineno] = kind
    return default, per_line


# `FROM [--platform=…] image [AS name]`: the image (or earlier stage) and the new stage's name.
DOCKER_FROM = re.compile(r"^\s*FROM\s+(?:--\S+\s+)*(\S+)(?:\s+AS\s+(\S+))?", re.IGNORECASE)
# A heredoc in an instruction: `<<EOF`, `<<-EOF`, `<<"EOF"`, `<<'EOF'`.
DOCKER_HEREDOC = re.compile(r"""<<(-?)(["']?)([A-Za-z_][A-Za-z0-9_]*)\2""")
DOCKER_SHELL = re.compile(r'^\s*SHELL\s+\[\s*"([^"]+)"', re.IGNORECASE)


def docker_heredocs(line: str) -> list[re.Match[str]]:
    """The heredoc operators of a Dockerfile line that are outside quotes (`RUN echo '<<EOF'` opens none;
    `<<"EOF"` is an operator with a quoted word). One linear scan."""
    found: list[re.Match[str]] = []
    quote = ""
    i = 0
    while i < len(line):
        char = line[i]
        if char == "\\" and quote != "'":
            i += 2
            continue
        if quote:
            if char == quote:
                quote = ""
        elif char in "'\"":
            quote = char
        elif line.startswith("<<", i):
            match = DOCKER_HEREDOC.match(line, i)
            if match:
                found.append(match)
                i = match.end()
                continue
        i += 1
    return found


def dockerfile_dialects(text: str) -> dict[int, tuple[bool, ...]]:
    """Per line, the shell of a Dockerfile's RUN instructions: /bin/sh until a `SHELL ["…", …]` instruction,
    whose first element is the shell of the instructions after it. Each `FROM` starts a stage: a new image
    starts again from /bin/sh, `FROM <earlier stage>` keeps that stage's shell. Heredoc bodies (`COPY <<EOF`)
    are file contents, not instructions, so a `SHELL` or `FROM` line inside one changes nothing.
    """
    per_line: dict[int, tuple[bool, ...]] = {}
    kind: tuple[bool, ...] = (False,)
    stages: dict[str, tuple[bool, ...]] = {}
    stage = ""
    ends: list[tuple[str, bool]] = []  # heredoc terminators still open, in order (word, `<<-` strips tabs)
    for lineno, line in logical_lines(text):  # an instruction may continue over `\` lines
        per_line[lineno] = kind
        if ends:
            word, strip_tabs = ends[0]
            if (line.lstrip("\t") if strip_tabs else line) == word:
                ends.pop(0)
            continue
        if line.lstrip().startswith("#"):  # a comment: no heredoc, no instruction
            continue
        ends = [(m.group(3), m.group(1) == "-") for m in docker_heredocs(line)]
        match = DOCKER_SHELL.match(line)
        if match:
            words = match.group(1).split()
            kind = shell_kind(words[0] if words else "")
            if stage:
                stages[stage] = kind
            continue
        source = DOCKER_FROM.match(line)
        if source:
            kind = stages.get(source.group(1).lower(), (False,))
            stage = (source.group(2) or "").lower()
            if stage:
                stages[stage] = kind
    return per_line


# `[override|export] SHELL = …` (also `:=`, `::=`, `:::=`): the value after the operator.
MAKE_SHELL = re.compile(r"\s*(?:(?:override|export)\s+)*SHELL\s*:{0,3}=")


def make_line(line: str) -> tuple[list[str] | None, str | None, list[str]]:
    """A Makefile line split as make reads it: the targets of a rule line (None: not a rule), the value of a
    `SHELL` assignment on it (`SHELL := v` or target-specific `t: SHELL := v`; None: none) and the prerequisites
    of a rule (normal and order-only, before any `;` recipe). Comments ignored."""
    if line.startswith("\t"):
        return None, None, []
    code = line.split("#", 1)[0]
    match = MAKE_SHELL.match(code)
    if match:
        return None, code[match.end() :], []
    colon = code.find(":")
    if colon <= 0 or "=" in code[:colon] or not code[:colon].strip():
        return None, None, []
    rest = code[colon + 1 :]
    rest = rest[1:] if rest.startswith(":") else rest  # `t:: …` double-colon rule
    if rest.startswith("="):  # `X := …`, `X ::= …`: an assignment
        return None, None, []
    match = MAKE_SHELL.match(rest)
    if match:
        return code[:colon].split(), rest[match.end() :], []
    prereqs = [word for word in rest.split(";", 1)[0].split() if word != "|"]
    return code[:colon].split(), None, prereqs


# `[override|export] NAME = value` (also `:=`, `::=`, `:::=`, `?=`, `+=`, `!=`): a make variable definition.
MAKE_VAR = re.compile(r"\s*(?:(?:override|export)\s+)*([A-Za-z_][A-Za-z0-9_.-]*)\s*(:{0,3}|[?+!])=(.*)")
MAKE_EXPAND_DEPTH = 8
MAKE_EXPAND_LIMIT = 100_000
# The characters and references that all expansions of one Makefile may read together: past it, every further
# expansion is unknown (and so read with every shell), never a clean answer.
MAKE_EXPAND_BUDGET = 1_000_000
# The value of a variable whose value cannot be known (`X != cmd`, or `X := $(UNKNOWN)`): a reference that
# never resolves.
MAKE_UNKNOWN = "$(\x00)"


class MakeVariables:
    """The variables of a Makefile as make knows them while it reads the file line by line: `=` and `?=` keep
    the text (expanded when used), `:=`, `::=` and `:::=` expand it at once, `+=` appends in the variable's own
    flavour, `!=` runs a command (unknown). Expansion shares one work budget and caches each variable's
    expansion until the next definition, so nested references (`A2 = $(A1)$(A1)…`) are expanded once each."""

    def __init__(self) -> None:
        self.values: dict[str, str] = {}
        self.simple: set[str] = set()
        self.cache: dict[str, tuple[str, bool]] = {}
        self.budget = MAKE_EXPAND_BUDGET

    def define(self, line: str) -> bool:
        """Read the line as a variable definition (comments removed); False if it is none."""
        if line.startswith("\t"):
            return False
        match = MAKE_VAR.match(line.split("#", 1)[0])
        if not match:
            return False
        name, operator, value = match.group(1), match.group(2), match.group(3).strip()
        self.cache.clear()  # any cached expansion may name this variable
        if operator == "!":
            self.values[name] = MAKE_UNKNOWN
            self.simple.add(name)
        elif operator == "?":
            if name not in self.values:
                self.values[name] = value
                self.simple.discard(name)
        elif operator == "+" and name in self.values:
            if name in self.simple:
                value = self.immediate(value)
            self.values[name] = self.values[name] + " " + value
        elif operator.startswith(":"):
            self.values[name] = self.immediate(value)
            self.simple.add(name)
        else:
            self.values[name] = value
            self.simple.discard(name)
        self.cache.clear()  # the right-hand side may have cached the old value (`X := $(X) more`)
        return True

    def immediate(self, value: str) -> str:
        expanded, known = self.expand(value)
        return expanded if known else MAKE_UNKNOWN  # `$$` stays escaped in the expanded text

    def expand(self, text: str, depth: int = 0) -> tuple[str, bool]:
        """`text` with `$(NAME)` and `${NAME}` references to known variables expanded (nested up to
        MAKE_EXPAND_DEPTH levels, at most MAKE_EXPAND_LIMIT characters) and whether every reference was known."""
        out: list[str] = []
        known = True
        size = 0
        i = 0
        while i < len(text):
            self.budget -= 1
            if self.budget < 0:
                return "".join(out), False
            char = text[i]
            if char == "$" and text[i + 1 : i + 2] in ("(", "{"):
                close = ")" if text[i + 1] == "(" else "}"
                end = text.find(close, i + 2)
                name = text[i + 2 : end] if end >= 0 else ""
                if end >= 0 and name in self.values and depth < MAKE_EXPAND_DEPTH:
                    cached = self.cache.get(name)
                    if cached is None:
                        cached = self.expand(self.values[name], depth + 1)
                        self.cache[name] = cached
                    value, value_known = cached
                    known = known and value_known
                    out.append(value)
                    size += len(value)
                    self.budget -= len(value)
                    i = end + 1
                else:
                    known = False
                    stop = end + 1 if end >= 0 else len(text)
                    out.append(text[i:stop])
                    size += stop - i
                    i = stop
            elif char == "$" and text[i + 1 : i + 2] == "$":
                out.append("$$")
                size += 2
                i += 2
            else:
                out.append(char)
                size += 1
                i += 1
            if size > MAKE_EXPAND_LIMIT:
                return "".join(out), False
        return "".join(out), known


def make_shell_kind(value: str) -> tuple[bool, ...]:
    """The dialect of a Makefile `SHELL` value: bash if a word names bash, sh if the command is a known sh,
    otherwise (a variable such as `$(MY_SHELL)`, an unknown program) both readings."""
    words = value.split()
    if any(shell_kind(word) == (True,) for word in words):
        return (True,)
    if not words or shell_kind(words[0]) == (False,):
        return (False,)
    return (True, False)


def makefile_dialects(text: str) -> tuple[tuple[bool, ...], dict[int, tuple[bool, ...]]]:
    """A Makefile's recipe shell: /bin/sh unless the last global `SHELL =` names another (comments ignored), and
    per recipe line the target-specific `target: SHELL := …` of its rule's targets (several targets: each
    reading). A target-specific value is inherited by the target's prerequisites (GNU make), so a prerequisite
    without its own value is read both with its default and with every shell it can inherit. Prerequisites that
    name variables are expanded as make reads the rule (with the definitions above it); one that stays unknown
    may be any target, so its shell then reaches every target without its own value."""
    lines = text.splitlines()
    default: tuple[bool, ...] = (False,)
    shells: dict[str, tuple[bool, ...]] = {}
    prereqs: dict[str, set[str]] = {}
    variables = MakeVariables()
    unresolved: set[str] = set()  # targets with a prerequisite list that names an unknown variable
    for line in lines:
        targets, value, needs = make_line(line)
        if targets is None and value is None and variables.define(line):
            continue
        if targets is not None and value is None:
            # make expands a rule's prerequisites as it reads the rule: with the values defined above it.
            expanded, known = variables.expand(" ".join(needs))
            for target in targets:
                prereqs.setdefault(target, set()).update(w for w in expanded.split() if w != "|")
                if not known:
                    unresolved.add(target)
        if value is None:
            continue
        kind = make_shell_kind(value)
        if targets is None:
            default = kind
        else:
            for target in targets:
                shells[target] = kind
    per_line: dict[int, tuple[bool, ...]] = {}
    if not shells:
        return default, per_line
    inherited: dict[str, set[bool]] = {}
    anywhere: set[bool] = set()  # readings that may reach any target (through an unknown prerequisite)
    for reading in (True, False):  # one walk per reading from all targets that set it: each node once
        todo = [child for parent, kind in shells.items() if reading in kind for child in prereqs.get(parent, ())]
        todo += [parent for parent, kind in shells.items() if reading in kind and parent in unresolved]
        seen: set[str] = set()
        while todo:
            child = todo.pop()
            if child in seen:
                continue
            seen.add(child)
            if child in shells and reading not in shells[child]:
                continue  # a child's own value wins over an inherited one, also for what it passes on
            if child in unresolved:
                anywhere.add(reading)
            if child not in shells:
                inherited.setdefault(child, set()).add(reading)
            todo.extend(prereqs.get(child, ()))
    current: tuple[bool, ...] | None = None
    continued = False
    for lineno, line in enumerate(lines, start=1):
        if continued or line.startswith("\t"):
            if current is not None:
                per_line[lineno] = current
        elif line.strip() and not line.lstrip().startswith("#"):
            targets, value, _ = make_line(line)
            current = None
            if targets is not None and value is None:
                kinds: set[bool] = set()
                for target in targets:
                    kinds.update(shells.get(target, default))
                    if target not in shells:
                        kinds.update(inherited.get(target, ()))
                        kinds.update(anywhere)
                current = tuple(sorted(kinds, reverse=True))
                per_line[lineno] = current  # `target: ; recipe`
        continued = line.endswith("\\")
    return default, per_line


def shell_dialects(path: str, text: str) -> tuple[tuple[bool, ...], dict[int, tuple[bool, ...]]]:
    """The shells a file's commands may run in (`True` = bash, `False` = POSIX sh such as dash), so `&>` is read
    as each of them would: a bash or sh shebang decides; a workflow step uses the shell Actions picks for it
    (workflow_dialects); a Makefile recipe uses /bin/sh unless `SHELL` names bash (makefile_dialects); a Dockerfile RUN uses /bin/sh unless
    an earlier `SHELL [...]` instruction names another; otherwise both readings are checked, the stricter one
    winning. Returns the file default and per-line overrides (by line number).
    """
    name = path.rsplit("/", 1)[-1].lower()
    first = text.split("\n", 1)[0]
    if first.startswith("#!"):
        words = first[2:].replace("/", " ").split()
        if any(word in ("bash", "zsh") for word in words):
            return (True,), {}
        if any(word in ("sh", "dash", "ash") for word in words):
            return (False,), {}
    if path.startswith(".github/workflows/") and name.endswith((".yml", ".yaml")):
        return workflow_dialects(text)
    if is_makefile(name):
        return makefile_dialects(text)
    if name == "dockerfile":
        return (False,), dockerfile_dialects(text)
    return (True, False), {}


def gh_tokens(args: str) -> list[str]:
    """Shell words of the gh arguments, quotes kept together, up to a control operator or comment."""
    text = strip_shell(args)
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
    return repo, tag


def logical_lines(text: str) -> list[tuple[int, str]]:
    """Lines with shell continuations (a trailing backslash) joined, numbered by their first line."""
    joined: list[tuple[int, str]] = []
    start = 0
    parts: list[str] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        if not parts:
            start = lineno
        # Only the backslash-newline pair is removed, as the shell does (`lat\` + `est` is `latest`).
        if line.endswith("\\") and not line.endswith("\\\\"):
            parts.append(line[:-1])
            continue
        parts.append(line)
        joined.append((start, "".join(parts)))
        parts = []
    if parts:
        joined.append((start, "".join(parts)))
    return joined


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
    default, per_line = shell_dialects(path, text)
    for lineno, raw in logical_lines(text):
        dialects = per_line.get(lineno, default)
        # In scripts and config files a comment is not run, so it is not a download; a redirection target is
        # kept, because it can run one (`>"$(curl …)"`).
        line = strip_comments(raw) if script else raw
        # A YAML `run` value is read as YAML gives it to the shell (`"\\x63url https:\\/\\/…"` is `curl https://…`):
        # URLs and FFmpeg names are searched in that view, and their positions mapped back to the line.
        view, source = decoded_line(line)
        line_names_ffmpeg = path_names_ffmpeg or "ffmpeg" in view.lower()
        # Each shell reading is checked on its own and the findings are merged: one reading's nested command
        # must not hide a download that the other reading sees (no shebang: both).
        # The gh downloads do not depend on the shell reading: they are found once per line.
        gh_findings: list[Finding] = []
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
            end = max(end, dl_end)
            # A decoded newline ends the command, unless it is quoted or escaped (part of an argument).
            args = view[dl_end : command_line_end(view, dl_end, end)]
            quoted = words[dl_start:dl_end] != view[dl_start:dl_end]
            if quoted and printed[index]:
                continue
            repo, tag = gh_download_args(args)
            if not ffmpeg_repo_ok(repo, configured):
                shown = describe_repo(repo, configured)
                gh_findings.append(Finding("R5.11", path, f"FFmpeg downloaded from {shown}, not {FFMPEG_HOME}", lineno))
            if not tag or tag.lower() == "latest":
                gh_findings.append(
                    Finding("R5.11", path, "FFmpeg release without a pinned tag (gh falls back to latest)", lineno)
                )
        merged: Counter[Finding] = Counter()
        for bash in dialects:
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
                        line_findings.append(
                            Finding("R5.11", path, f"FFmpeg downloaded from {host}, not {FFMPEG_HOME}", lineno)
                        )
            merged |= Counter(line_findings)  # the larger count of each finding
        merged += Counter(gh_findings)
        for finding, count in merged.items():
            findings.extend([finding] * count)
    return findings


def check_conda(path: str, text: str) -> list[Finding]:
    makefile = is_makefile(path.rsplit("/", 1)[-1].lower())
    default, per_line = shell_dialects(path, text)
    findings: list[Finding] = []
    for lineno, raw in logical_lines(text):
        dialects = per_line.get(lineno, default)
        # A comment (`# Previously: conda install numpy`) does not run; quoted text and redirection targets
        # (which can run a substitution) are kept (the stricter reading).
        line = strip_comments(raw)
        if (
            CONDA_CMD.search(line)
            or runs_command(line, CONDA_TOOLS, True, makefile, dialects)
            or CONDA_ACTION.search(line)
        ):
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
    # The matrix keys a job's `runs-on` names are runners in that job only (heredoc text names none).
    runner_keys: dict[int, set[str]] = {}
    for job, line, in_scalar in zip(jobs, lines, scalars, strict=True):
        runs_on = None if in_scalar else RUNS_ON.match(line.split("#", 1)[0])
        if runs_on:
            runner_keys.setdefault(job, set()).update(RUNS_ON_MATRIX.findall(runs_on.group(1)))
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
            for value in values:
                if value and not value.startswith("ubuntu-"):
                    findings.append(
                        Finding("R5.1", path, f"matrix {key} `{value}` is not an Ubuntu x86_64 runner", lineno)
                    )
        foreign = FOREIGN_TARGET.search(code)
        if foreign:
            findings.append(Finding("R5.1", path, f"`{foreign.group(0)}` is not the Linux x86_64 target", lineno))
    return findings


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
