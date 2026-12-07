# SPDX-License-Identifier: GPL-3.0-or-later
"""Structural secret redaction, applied before anything is indexed or stored."""
from __future__ import annotations

import re

_RULES: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("private-key", re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\Z)", re.S)),
    ("github-token", re.compile(r"\b(?:gh[pousr]_[A-Za-z0-9]{20,255}|github_pat_[A-Za-z0-9_]{20,255})\b")),
    ("auth-header", re.compile(r"(?i)\b(authorization|proxy-authorization)\s*[:=]\s*(?:bearer|basic|token)?\s*[^\s'\"]{6,}")),
    ("bearer", re.compile(r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]{16,}")),
    ("named-secret", re.compile(
        r"(?i)\b([A-Z0-9_]*(?:TOKEN|SECRET|PASSWORD|PASSWD|API_?KEY|PRIVATE_?KEY|CREDENTIAL)[A-Z0-9_]*)\s*[=:]\s*"
        r"(?!\[REDACTED)(?:\"[^\"\n]*\"|'[^'\n]*'|[^\s\"']+)")),
    ("hex-token", re.compile(r"\b[0-9a-fA-F]{64}\b")),
)


def redact(text: str) -> tuple[str, int]:
    """Return (text with secrets replaced by ``[REDACTED:type]``, number of replacements)."""
    count = 0
    for kind, pattern in _RULES:
        if kind in ("auth-header", "named-secret"):
            def _keep_name(m: re.Match[str], kind: str = kind) -> str:
                return f"{m.group(1)}=[REDACTED:{kind}]"
            text, n = pattern.subn(_keep_name, text)
        else:
            text, n = pattern.subn(f"[REDACTED:{kind}]", text)
        count += n
    return text, count
