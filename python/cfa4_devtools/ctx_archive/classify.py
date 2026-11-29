# SPDX-License-Identifier: GPL-3.0-or-later
"""Evidence vs work classification (plan G4). Doubt resolves to evidence: the raw output stays unfiltered."""
from __future__ import annotations

import re

EVIDENCE = "evidence"
WORK = "work"

_EVIDENCE_TOOLS = frozenset({"cfa4-ci-runner", "ci", "gate", "xtask-ci", "full-validation"})
_EVIDENCE_COMMAND = re.compile(
    r"cargo\s+xtask\s+(?:ci|fmt-check|layers|assets)|cargo\s+(?:test|clippy|fmt)\b|full-validation|"
    r"pytest\b|ruff\s+check|mypy\b|check-runs?",
    re.I,
)


def classify(tool: str, label: str = "", explicit: str | None = None) -> str:
    """``explicit`` (evidence/work) wins; otherwise gate-like tools and commands are evidence."""
    if explicit in (EVIDENCE, WORK):
        return explicit
    if label.lower().startswith("evidence:") or tool.lower() in _EVIDENCE_TOOLS:
        return EVIDENCE
    if _EVIDENCE_COMMAND.search(label) or _EVIDENCE_COMMAND.search(tool):
        return EVIDENCE
    return WORK
