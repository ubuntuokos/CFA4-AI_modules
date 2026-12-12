# SPDX-License-Identifier: GPL-3.0-or-later
"""Audit adapter (D4b, D-Q2): exposure-changing verbs are written to ``cfa4_audit`` first and fail closed.

``cfa4_audit`` (psycopg, PostgreSQL) is imported lazily; the connection string comes from ``CFA4_DB_CONNINFO``.
Without the module, the setting or the database the sink raises ``AUDIT_UNAVAILABLE`` and the caller changes nothing.
The read-only verbs (``list``, ``validate``, ``scan``, ``review``) never touch it.
"""
from __future__ import annotations

import os
import uuid
from datetime import UTC, datetime
from typing import Any, Protocol

from .errors import AUDIT_UNAVAILABLE, SkillQaError

APP = "cfa4_devtools"
SUBJECT_TYPE = "skill"
_NAMESPACE = uuid.UUID("5c0a4f0e-6a77-4c1e-9b0f-2f7b6d1b7e11")


class AuditSink(Protocol):
    def record(self, action: str, input_sha256: str, actor_kind: str, outcome: str, change: dict[str, Any], reason_code: str | None) -> None: ...


def subject_id(input_sha256: str) -> uuid.UUID:
    """Stable UUID of a skill content hash (the audit chain keys subjects by UUID)."""
    return uuid.uuid5(_NAMESPACE, input_sha256)


class PostgresSink:
    def __init__(self, conninfo: str) -> None:
        self._conninfo = conninfo

    def record(self, action: str, input_sha256: str, actor_kind: str, outcome: str, change: dict[str, Any], reason_code: str | None) -> None:
        try:
            import psycopg

            from cfa4_audit.event import ActorKind, AuditEvent, Outcome
            from cfa4_audit.store import unit

            event = AuditEvent(
                app=APP,
                action=action,
                actor_kind=ActorKind(actor_kind),
                actor_ref=os.environ.get("USER", "unknown")[:80] or "unknown",
                subject_type=SUBJECT_TYPE,
                subject_id=subject_id(input_sha256),
                outcome=Outcome(outcome),
                occurred_at=datetime.now(UTC),
                scope={"input_sha256": input_sha256},
                change=change,
                reason_code=reason_code,
            )
            with psycopg.connect(self._conninfo, connect_timeout=5) as conn, unit(conn) as u:
                u.record(event)
        except Exception as exc:  # any failure, import included, means the action must not happen
            raise SkillQaError(AUDIT_UNAVAILABLE, f"the audit log cannot be written ({type(exc).__name__})") from exc


def default_sink() -> AuditSink:
    conninfo = os.environ.get("CFA4_DB_CONNINFO")
    if not conninfo:
        raise SkillQaError(AUDIT_UNAVAILABLE, "no audit database is configured (CFA4_DB_CONNINFO)")
    return PostgresSink(conninfo)
