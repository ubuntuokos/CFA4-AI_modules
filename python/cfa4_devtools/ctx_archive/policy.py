# SPDX-License-Identifier: GPL-3.0-or-later
"""Opt-in policy (plan CM7): the tool refuses to run until the policy file enables it. Fail closed."""
from __future__ import annotations

import os
import tomllib
from dataclasses import dataclass
from pathlib import Path
from typing import Any

DEFAULT_POLICY = Path(__file__).resolve().parents[3] / "config/dev/ctx-archive.toml"


class PolicyError(ValueError):
    """Unreadable or invalid policy, or the tool is disabled."""


@dataclass(frozen=True)
class Policy:
    enabled: bool
    retention_days: float


def load(path: Path | None = None) -> Policy:
    target = path or Path(os.environ.get("CFA4_CTX_ARCHIVE_POLICY", str(DEFAULT_POLICY)))
    try:
        data: dict[str, Any] = tomllib.loads(target.read_text(encoding="utf-8"))
        section = data["ctx_archive"]
        limits = data["limits"]
        if data.get("schema") != 1:
            raise PolicyError("unknown policy schema")
        # These are fixed properties of the tool; a policy that claims otherwise is wrong, not a setting.
        if section.get("network") is not False or section.get("auto_inject") is not False:
            raise PolicyError("policy must keep network=false and auto_inject=false")
        enabled = section["enabled"]
        retention = limits["retention_days"]
        if type(enabled) is not bool or isinstance(retention, bool) or not isinstance(retention, int | float):
            raise PolicyError("invalid policy value types")
        if not 0 < retention <= 365:
            raise PolicyError("retention_days must be in (0, 365]")
        return Policy(enabled, float(retention))
    except (OSError, KeyError, tomllib.TOMLDecodeError, AttributeError, TypeError) as exc:
        raise PolicyError(f"policy unreadable or invalid ({target}): {exc}") from exc


def require_enabled(path: Path | None = None) -> Policy:
    policy = load(path)
    if not policy.enabled:
        raise PolicyError("ctx_archive is disabled by policy (config/dev/ctx-archive.toml, enabled=false)")
    return policy
