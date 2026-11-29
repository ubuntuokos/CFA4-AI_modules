# SPDX-License-Identifier: GPL-3.0-or-later
"""CFA4 skill quality & security tooling (CFA4-DEV-NVIDIA-SKILLEVALUATOR-001, D layer).

D1: intake and parser. A skill directory is read as hostile data, never executed, and stored
content-addressed in the skill registry. Later work packages (D2-D5) add validation, the
SkillSpector adapter, the quality gate and reports.
"""
from __future__ import annotations

from .errors import SkillQaError
from .intake import DEFAULT_LIMITS, IntakeLimits, SkillSource, read_skill

__all__ = ["DEFAULT_LIMITS", "IntakeLimits", "SkillQaError", "SkillSource", "read_skill"]
