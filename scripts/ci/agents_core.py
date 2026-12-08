#!/usr/bin/env python3
"""The shared agent-rules core (AGENTS.md) of the CFA4 repositories.

CFA4-editor holds the reference AGENTS.md. Every other CFA4 repository carries the
same text; the only difference allowed is that a relative link to a file the
repository does not have points to CFA4-editor's main branch instead
(CFA4-DEV-RULES-SYNC-001).

    agents_core.py hash            print the normalised SHA-256 of ./AGENTS.md
    agents_core.py check           compare it with docs/rules/agents-core.sha256
    agents_core.py sync DEST_ROOT  copy the core into another repository checkout,
                                   write its hash file and the @AGENTS.md import

Runs without network or compilation (fits the fast, non-compiling cfa4-gate).
"""

from __future__ import annotations

import hashlib
import os
import re
import sys
from pathlib import Path

EDITOR_BLOB = "https://github.com/ubuntuokos/CFA4-editor/blob/main/"
HASH_FILE = Path("docs/rules/agents-core.sha256")
LINK = re.compile(r"\]\(([^)#\s]+)(#[^)\s]*)?\)")


def normalise(text: str) -> str:
    """Drop the editor prefix, so a synced copy hashes like the reference."""
    return text.replace("](" + EDITOR_BLOB, "](")


def core_hash(text: str) -> str:
    return hashlib.sha256(normalise(text).encode("utf-8")).hexdigest()


def relink(text: str, dest_root: Path) -> str:
    """Point relative links whose target is missing in dest_root to the editor."""

    def fix(m: re.Match[str]) -> str:
        target, frag = m.group(1), m.group(2) or ""
        if re.match(r"^[a-z]+:", target):
            return m.group(0)
        path = os.path.normpath(target)
        if (dest_root / path).exists():
            return m.group(0)
        return "](" + EDITOR_BLOB + path + frag + ")"

    return LINK.sub(fix, text)


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def cmd_check(root: Path) -> int:
    agents, hash_file = root / "AGENTS.md", root / HASH_FILE
    if not agents.is_file() or not hash_file.is_file():
        print(f"agents-core: missing {agents} or {hash_file}", file=sys.stderr)
        return 1
    want = read(hash_file).split()[0] if read(hash_file).split() else ""
    got = core_hash(read(agents))
    if got != want:
        print(
            "agents-core: AGENTS.md differs from the shared CFA4 core "
            f"(got {got}, want {want}). Change the core in CFA4-editor first, then "
            "sync it with scripts/ci/agents_core.py sync.",
            file=sys.stderr,
        )
        return 1
    claude = root / "CLAUDE.md"
    if not claude.is_file() or read(claude).splitlines()[:1] != ["@AGENTS.md"]:
        print("agents-core: the first line of CLAUDE.md must be @AGENTS.md", file=sys.stderr)
        return 1
    print(f"agents-core: OK ({got})")
    return 0


def cmd_sync(root: Path, dest_root: Path) -> int:
    text = read(root / "AGENTS.md")
    (dest_root / "AGENTS.md").write_text(relink(text, dest_root), encoding="utf-8")
    (dest_root / HASH_FILE).parent.mkdir(parents=True, exist_ok=True)
    (dest_root / HASH_FILE).write_text(core_hash(text) + "  AGENTS.md\n", encoding="utf-8")
    claude = dest_root / "CLAUDE.md"
    body = read(claude) if claude.is_file() else ""
    if body.splitlines()[:1] != ["@AGENTS.md"]:
        claude.write_text("@AGENTS.md\n\n" + body, encoding="utf-8")
    print(f"agents-core: synced to {dest_root}")
    return 0


def main(argv: list[str]) -> int:
    root = Path.cwd()
    if argv[1:2] == ["hash"]:
        print(core_hash(read(root / "AGENTS.md")))
        return 0
    if argv[1:2] == ["check"]:
        return cmd_check(root)
    if argv[1:2] == ["sync"] and len(argv) == 3:
        return cmd_sync(root, Path(argv[2]))
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
