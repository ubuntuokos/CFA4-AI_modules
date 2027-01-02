# SPDX-License-Identifier: GPL-3.0-or-later
"""Lifecycle state machine (D4b): gate, activate, deactivate, quarantine, release.

States: ``imported`` -> ``validated`` -> ``approved`` | ``review`` | ``blocked`` | ``quarantined`` -> ``active`` | ``disabled``.
Informational entries (``validated``, ``reviewed``) never move the exposure state. Every verb here is audited first
and fails closed (``AUDIT_UNAVAILABLE``); a refused transition writes nothing.

Quarantine, deactivation and a gate that turns ``review`` or ``blocked`` also remove the unchanged installed copies
(``removed`` / ``left_behind`` in the answer); an entry with an unchanged installed copy cannot be deleted.
One version of a name is active at a time: activating one deactivates the other (``deactivated`` in the answer).
Going back needs no extra verb: ``gate``, ``activate`` and the harness install of the older entry.
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from . import harness_install, registry
from .audit import AuditSink
from .errors import (
    SKILL_BAD_TRANSITION,
    SKILL_BLOCKED,
    SKILL_CONFIRM_REQUIRED,
    SKILL_STILL_INSTALLED,
    SKILLQA_REVIEW_INVALID,
    SkillQaError,
)
from .gate import GateInput, Policy, acknowledgeable, evaluate

LIFECYCLE = ("approved", "review", "blocked", "quarantined", "active", "disabled", "released")
ACTORS = ("os_user", "agent", "system")
GATE_ALLOWED_FROM = ("imported", "validated", "reviewed", "approved", "review", "blocked", "disabled", "released")
MAX_REASON = 500


def current_state(directory: Path) -> str:
    states = registry.read_states(directory)
    for entry in reversed(states):
        if entry.get("state") in LIFECYCLE:
            return str(entry["state"])
    return str(states[-1].get("state")) if states else "imported"


def _bad(frm: str, verb: str) -> SkillQaError:
    return SkillQaError(SKILL_BAD_TRANSITION, f"{verb} is not allowed from state {frm}")


def _reason(text: str | None, required: bool) -> str | None:
    cleaned = "".join(c for c in (text or "") if c.isprintable()).strip()
    if required and not cleaned:
        raise SkillQaError(SKILL_CONFIRM_REQUIRED, "a reason is required")
    return cleaned[:MAX_REASON] or None


def gather(directory: Path) -> GateInput:
    """Collect the recorded evidence of one skill; whatever is missing makes the mandatory check missing."""
    validation = registry.last_validation(directory)
    scan = registry.last_scan(directory)
    review = registry.last_review(directory)
    checks = {"intake": "done", "compat": "missing", "validation": "missing", "scan": "missing", "review": "missing"}
    findings: list[dict[str, Any]] = []
    if validation is not None and validation.get("mode") in ("full", "revalidate"):
        checks["validation"] = checks["compat"] = "done"
        findings += [f for f in validation.get("findings", []) if isinstance(f, dict)]
    if scan is not None and scan.get("coverage") == "complete" and not scan.get("incomplete"):
        checks["scan"] = "done"
    if scan is not None:
        findings += [f for f in scan.get("findings", []) if isinstance(f, dict)]
    verdict = None
    acknowledged: frozenset[str] = frozenset()
    if review is not None:
        checks["review"] = "done"
        verdict = review.get("verdict")
        # only a person's acknowledgement counts (D61); the review is bound to this content hash
        listed = review.get("acknowledged")
        if review.get("actor_kind") == "os_user" and isinstance(listed, list):
            acknowledged = frozenset(x for x in listed if isinstance(x, str))
    origin = registry.manifest(directory).get("origin") or {}
    return GateInput(
        findings=findings,
        checks=checks,
        origin_known=bool(origin.get("label") or origin.get("git_commit")),
        review_verdict=verdict if isinstance(verdict, str) else None,
        acknowledged=acknowledged,
    )


def _audit(sink: AuditSink, action: str, directory: Path, actor: str, frm: str, to: str, reason_code: str | None = None, extra: dict[str, Any] | None = None) -> None:
    sink.record(action, directory.name, actor, "success", {"from": frm, "to": to, **(extra or {})}, reason_code)


def gate(directory: Path, policy: Policy, sink: AuditSink, actor: str) -> dict[str, Any]:
    frm = current_state(directory)
    if frm not in GATE_ALLOWED_FROM:
        raise _bad(frm, "gate")
    evidence = gather(directory)
    result = evaluate(policy, evidence)
    to = {"PASS": "approved", "WARN": "approved", "REVIEW": "review", "BLOCK": "blocked"}[result["gate"]]
    critical = any(f.get("severity") == "CRITICAL" for f in evidence.findings)
    _audit(sink, "skill.gated", directory, actor, frm, to, extra={"gate": result["gate"], "policy_version": policy.version})
    registry.append_lifecycle(directory, to, actor_kind=actor, gate=result["gate"], policy_version=policy.version, critical=critical, reasons=result["reasons"])
    withdrawn = harness_install.withdraw(directory, sink, actor) if to in ("review", "blocked") else {}
    return {**result, "state": to, "previous_state": frm, **withdrawn}


def review(directory: Path, policy: Policy, sink: AuditSink, actor: str, reviewer: str, verdict: str, note: str, acknowledge: list[str]) -> dict[str, Any]:
    """Record a review. Audited first and fail closed (D-Q2); an acknowledgement (D61) is a person's only."""
    reviewer, note = registry.check_review(reviewer, verdict, note)
    items = sorted(set(acknowledge))
    if items:
        if verdict != "APPROVE" or actor != "os_user":
            raise SkillQaError(SKILLQA_REVIEW_INVALID, "only a person's APPROVE can acknowledge")
        unknown = set(items) - set(acknowledgeable(policy, gather(directory)))
        if unknown:
            raise SkillQaError(SKILLQA_REVIEW_INVALID, "cannot be acknowledged: " + ", ".join(sorted(unknown))[:200])
    frm = current_state(directory)
    _audit(sink, "skill.reviewed", directory, actor, frm, frm, extra={"verdict": verdict, "acknowledged": items})
    return registry.record_review(directory, reviewer, verdict, note, actor_kind=actor, acknowledged=items)


def _last_gate(directory: Path) -> dict[str, Any] | None:
    for entry in reversed(registry.read_states(directory)):
        if "gate" in entry:
            return dict(entry)
    return None


def activate(directory: Path, policy: Policy, sink: AuditSink, actor: str, confirm: bool, override_reason: str | None) -> dict[str, Any]:
    frm = current_state(directory)
    if not confirm:
        raise SkillQaError(SKILL_CONFIRM_REQUIRED, "activation needs --confirm")
    override = None
    if frm == "approved":
        pass
    elif frm == "blocked":
        gate_entry = _last_gate(directory) or {}
        if gate_entry.get("critical") is True and not policy.allow_override_critical:
            raise SkillQaError(SKILL_BLOCKED, "a critical finding can never be overridden")
        if not policy.allow_override_block:
            raise SkillQaError(SKILL_BLOCKED, "the policy does not allow overriding a blocked skill")
        override = _reason(override_reason, True)
    else:
        raise _bad(frm, "activate")
    # one active version per name: the others go first (that only narrows exposure), with their installed copies
    deactivated = [
        {"input_sha256": other.name, **deactivate(other, sink, actor)}
        for other in registry.same_name(directory)
        if current_state(other) == "active"
    ]
    _audit(sink, "skill.activated", directory, actor, frm, "active", "OVERRIDE" if override else None, {"override_reason": override} if override else None)
    entry = registry.append_lifecycle(directory, "active", actor_kind=actor, **({"override_reason": override} if override else {}))
    return {"state": "active", "previous_state": frm, "entry": entry, "deactivated": deactivated}


def deactivate(directory: Path, sink: AuditSink, actor: str) -> dict[str, Any]:
    frm = current_state(directory)
    if frm != "active":
        raise _bad(frm, "deactivate")
    _audit(sink, "skill.deactivated", directory, actor, frm, "disabled")
    registry.append_lifecycle(directory, "disabled", actor_kind=actor)
    return {"state": "disabled", "previous_state": frm, **harness_install.withdraw(directory, sink, actor)}


def quarantine(directory: Path, sink: AuditSink, actor: str, reason: str | None) -> dict[str, Any]:
    frm = current_state(directory)
    if frm == "quarantined":
        raise _bad(frm, "quarantine")
    why = _reason(reason, True)
    _audit(sink, "skill.quarantined", directory, actor, frm, "quarantined", extra={"reason": why})
    registry.append_lifecycle(directory, "quarantined", actor_kind=actor, reason=why)
    return {"state": "quarantined", "previous_state": frm, **harness_install.withdraw(directory, sink, actor)}


def release(directory: Path, sink: AuditSink, actor: str) -> dict[str, Any]:
    """Leave quarantine. Never straight to approved: the skill must pass the gate again."""
    frm = current_state(directory)
    if frm != "quarantined":
        raise _bad(frm, "release")
    _audit(sink, "skill.released", directory, actor, frm, "released")
    registry.append_lifecycle(directory, "released", actor_kind=actor)
    return {"state": "released", "previous_state": frm, "requires": "gate"}


def delete(root: Path, directory: Path, sink: AuditSink, actor: str, confirm: bool, reason: str | None) -> dict[str, Any]:
    """Erase a skill's registry entry (content, reports, state log). An active skill must be deactivated first.

    The audit row is written first (fail closed) and carries the content hash and the event, never the skill's content;
    only a content-free tombstone stays in the registry.
    """
    if not confirm:
        raise SkillQaError(SKILL_CONFIRM_REQUIRED, "deletion needs --confirm")
    frm = current_state(directory)
    if frm == "active":
        raise _bad(frm, "delete")
    installed = harness_install.install_status(directory)
    if any(row["status"] == "intact" for row in installed):
        raise SkillQaError(SKILL_STILL_INSTALLED, "an installed copy remains; uninstall, deactivate or quarantine first")
    left = [harness_install.left_behind(r["target"], "changed after the install; not removed") for r in installed if r["status"] == "changed"]
    why = _reason(reason, False)
    _audit(sink, "skill.deleted", directory, actor, frm, "deleted", extra={"reason": why} if why else None)
    registry.delete_skill(root, directory, actor, frm, why)
    return {"state": "deleted", "previous_state": frm, "left_behind": left}
