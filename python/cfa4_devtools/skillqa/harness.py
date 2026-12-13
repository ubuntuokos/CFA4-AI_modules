# SPDX-License-Identifier: GPL-3.0-or-later
"""Harness profile (SKILLEVALUATOR P4): which harnesses CFA4 can really say something about.

Plan (HATRALEVO-TELJES-TERV 1.0, P4): only the paths that exist are profiled: Claude Code
(``.claude/skills/<name>/SKILL.md``, user and project level) and MCP (``cfa4-cli mcp``, which
reaches the registry through the ``skill.*`` commands). Every other harness is ``NOT_TESTED``;
ThinkRail and Pi are ``UNSUPPORTED`` while they are paused. This is static: running a skill under
a harness is Tier 3 (P8). Nothing here reads the skill's text into a finding.
"""
from __future__ import annotations

from typing import Final

LOADABLE: Final = "LOADABLE"
NOT_LOADED: Final = "NOT_LOADED"
NOT_TESTED: Final = "NOT_TESTED"
UNSUPPORTED: Final = "UNSUPPORTED"

#: Harnesses with a real path: the front matter decides LOADABLE / NOT_LOADED.
TESTED: Final = ("claude-code", "mcp")
#: Paused harnesses (D-C2): never reported as anything but UNSUPPORTED.
UNSUPPORTED_HARNESSES: Final = ("thinkrail", "pi")
#: Everything else is known by name only.
UNTESTED_HARNESSES: Final = ("codex", "copilot-cli", "hermes", "openclaw", "opencode")

HARNESSES: Final = TESTED + UNTESTED_HARNESSES + UNSUPPORTED_HARNESSES

#: Where a skill must be placed for a tested harness (shown in the report, never written here).
PATHS: Final = {
    "claude-code": (".claude/skills/<name>/SKILL.md", "~/.claude/skills/<name>/SKILL.md"),
    "mcp": ("cfa4-cli mcp (skill.* commands)",),
}


def status_of(harness: str, loadable: bool) -> str:
    """The profile status of one harness for a skill whose front matter is (or is not) loadable."""
    if harness in TESTED:
        return LOADABLE if loadable else NOT_LOADED
    if harness in UNSUPPORTED_HARNESSES:
        return UNSUPPORTED
    return NOT_TESTED
