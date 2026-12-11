#!/usr/bin/env python3
"""Fail when a static-analysis suppression has no written reason (docs/security-triage.md).

Checked markers: `nosemgrep`, `nosec`, `cppcheck-suppress`. The same line must contain
`reason:` followed by text. Usage: python3 -I scripts/ci/check-suppressions.py [root]
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

MARKER = re.compile(r"(?:#|//|/\*)\s*(nosemgrep|nosec|cppcheck-suppress)\b")
REASON = re.compile(r"reason:\s*\S")
SUFFIXES = {".py", ".rs", ".c", ".cc", ".cpp", ".h", ".hpp", ".js"}
SKIP = ("vendor/", "docs/", ".semgrep/", "scripts/ci/check-suppressions.py")


def main() -> int:
    root = Path(sys.argv[1] if len(sys.argv) > 1 else ".").resolve()
    files = subprocess.run(
        ["git", "-C", str(root), "ls-files"], capture_output=True, text=True, check=True
    ).stdout.splitlines()
    bad: list[str] = []
    for rel in files:
        if Path(rel).suffix not in SUFFIXES or rel.startswith(SKIP):
            continue
        try:
            text = (root / rel).read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        for number, line in enumerate(text.splitlines(), 1):
            if MARKER.search(line) and not REASON.search(line):
                bad.append(f"{rel}:{number}: suppression without `reason: ...`")
    for item in bad:
        print(f"::error::{item}")
    print(f"suppressions without reason: {len(bad)}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
