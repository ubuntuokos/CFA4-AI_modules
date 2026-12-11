#!/usr/bin/env python3
"""The shared agent-rules core (AGENTS.md) of the CFA4 repositories.

CFA4-editor holds the reference AGENTS.md. Every other CFA4 repository carries the
same text; the only difference allowed is that a relative link to a file the
repository does not have points to CFA4-editor's main branch instead
(CFA4-DEV-RULES-SYNC-001). Below the marker line `<!-- repo-specifikus kiegészítés -->` a
repository may keep its owner-approved repository-specific section (R0.7); it is not part of
the core, so the hash ignores it and sync keeps the destination's own section.

    agents_core.py hash            print the normalised SHA-256 of ./AGENTS.md
    agents_core.py check           compare it with docs/rules/agents-core.sha256
    agents_core.py sync DEST_ROOT  copy the core into another repository checkout,
                                   write its hash file and the @AGENTS.md import

Runs without network or compilation (fits the fast, non-compiling cfa4-gate). The shell
entry points of the plan, scripts/rules/check-agents-core.sh and sync-agents-core.sh, call it.
"""

from __future__ import annotations

import hashlib
import os
import re
import sys
from pathlib import Path

EDITOR_BLOB = "https://github.com/ubuntuokos/CFA4-editor/blob/main/"
HASH_FILE = Path("docs/rules/agents-core.sha256")
MARKER = "<!-- repo-specifikus kiegészítés -->"
# Target, optional #fragment and optional Markdown title ("…", '…' or (…)).
LINK = re.compile(r"\]\(([^)#\s]+)(#[^)\s]*)?(\s+(?:\"[^\"]*\"|'[^']*'|\([^)]*\)))?\)")


def split(text: str) -> tuple[str, str]:
    """The core, and the repository-specific section from the marker on ("" if none)."""
    core, marker, rest = text.partition(MARKER)
    return core.rstrip() + "\n", (marker + rest) if marker else ""


def normalise(text: str) -> str:
    """Keep only the core and drop the editor prefix, so a synced copy hashes like the reference."""
    return split(text)[0].replace("](" + EDITOR_BLOB, "](")


def core_hash(text: str) -> str:
    return hashlib.sha256(normalise(text).encode("utf-8")).hexdigest()


def relink(text: str, dest_root: Path) -> str:
    """Point relative links whose target is missing in dest_root to the editor."""

    def fix(m: re.Match[str]) -> str:
        target, frag, title = m.group(1), m.group(2) or "", m.group(3) or ""
        if re.match(r"^[a-z]+:", target):
            return m.group(0)
        path = os.path.normpath(target)
        if (dest_root / path).exists():
            return m.group(0)
        # Keep the original spelling (e.g. a leading ./) so `normalise` restores the source text exactly
        # and the synced copy hashes like the reference; browsers resolve the ./ segment in the URL.
        return "](" + EDITOR_BLOB + target + frag + title + ")"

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


def _pristine(root: Path) -> bool:
    """True if root/AGENTS.md (without a marker, so wholly hashed) matches its recorded core hash."""
    hash_file = root / HASH_FILE
    want = read(hash_file).split()[:1] if hash_file.is_file() else []
    return bool(want) and core_hash(read(root / "AGENTS.md")) == want[0]


def cmd_sync(root: Path, dest_root: Path) -> int:
    # Normalise first, so a copy synced from a non-editor repo gets relative links back where the files exist.
    text = normalise(read(root / "AGENTS.md"))
    dest = dest_root / "AGENTS.md"
    if dest.is_file() and MARKER not in read(dest) and not _pristine(dest_root):
        # Text outside the marker would be lost: the destination must be migrated by hand first.
        print(
            f"agents-core: {dest} has no '{MARKER}' marker and is not an unchanged synced core; "
            "move its repository-specific text below the marker (R0.7), then sync again.",
            file=sys.stderr,
        )
        return 1
    local = split(read(dest))[1] if dest.is_file() else ""
    out = relink(text, dest_root) + ("\n" + local if local else "")
    dest.write_text(out, encoding="utf-8")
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
