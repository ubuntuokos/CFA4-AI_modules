# SPDX-License-Identifier: GPL-3.0-or-later
"""Stable, English error codes of the skill QA tooling (the GUI translates them)."""
from __future__ import annotations

SKILL_NOT_FOUND = "SKILL_NOT_FOUND"
SKILL_INVALID_ARCHIVE = "SKILL_INVALID_ARCHIVE"
SKILL_LIMIT_EXCEEDED = "SKILL_LIMIT_EXCEEDED"
SKILL_PATH_ESCAPE = "SKILL_PATH_ESCAPE"
SKILL_IO_ERROR = "SKILL_IO_ERROR"
SKILL_UNKNOWN_ID = "SKILL_UNKNOWN_ID"
SKILL_AMBIGUOUS_ID = "SKILL_AMBIGUOUS_ID"
SCANNER_MISSING = "SCANNER_MISSING"
SKILLQA_INTERNAL = "SKILLQA_INTERNAL"
SKILLQA_BAD_ARGUMENTS = "SKILLQA_BAD_ARGUMENTS"
SKILLQA_TIMEOUT = "SKILLQA_TIMEOUT"
SKILLQA_OUTPUT_INVALID = "SKILLQA_OUTPUT_INVALID"


class SkillQaError(Exception):
    """A skill cannot be imported or read. ``code`` is stable; ``detail`` is for humans and logs."""

    def __init__(self, code: str, detail: str) -> None:
        super().__init__(f"{code}: {detail}")
        self.code = code
        self.detail = detail
SKILLQA_POLICY_INVALID = "SKILLQA_POLICY_INVALID"
SKILLQA_REVIEW_INVALID = "SKILLQA_REVIEW_INVALID"
