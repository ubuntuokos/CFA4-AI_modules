# SPDX-License-Identifier: GPL-3.0-or-later
"""D4a: the single Quality Gate evaluator (FINAL 1.2 §7). Pure function: no I/O besides loading the policy file.

PASS/WARN/REVIEW/BLOCK. A missing mandatory check is ``INCOMPLETE`` and can only give REVIEW (or BLOCK for
a blocking finding), never PASS or WARN. The repo skill maps PASS=APPROVE, REVIEW=CAUTION, BLOCK=REJECT.
"""
from __future__ import annotations

import tomllib
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from .errors import SKILLQA_POLICY_INVALID, SkillQaError

SEVERITIES = ("CRITICAL", "HIGH", "MEDIUM", "LOW", "INFO")
RANK = {s: i for i, s in enumerate(SEVERITIES)}
MANDATORY = ("intake", "validation", "scan", "review", "compat")
VERDICTS = ("APPROVE", "CAUTION", "REJECT")
_POLICY_NAME = "skillqa-policy.toml"


def _default_policy() -> Path:
    """The policy shipped with the installed package, else the checkout's (PK-1, plan 15.2).

    Installed: ``<prefix>/lib/cfa4/python/cfa4_devtools/skillqa/gate.py`` and the policy under
    ``<prefix>/share/cfa4/skills/policy/`` (deb and tar ``/usr``).
    There is no user override: a new policy comes only with a new package (so ``policy_version`` is traceable).
    """
    here = Path(__file__).resolve()
    if len(here.parents) > 5:
        packaged = here.parents[5] / "share" / "cfa4" / "skills" / "policy" / _POLICY_NAME
        if packaged.is_file():
            return packaged
    return here.parents[3] / "config" / "dev" / _POLICY_NAME


DEFAULT_POLICY = _default_policy()

_SCHEMA: dict[str, dict[str, type]] = {
    "blocking": {"min_severity": str, "id_contains": list},
    "pass": {"allow_severities": list, "optional_missing_gives_warn": bool},
    "review": {"unknown_origin": bool, "reviewer_caution": bool, "high_finding": bool, "human_acknowledge": bool},
    "override": {"allow_block": bool, "allow_critical": bool},
}


@dataclass(frozen=True)
class Policy:
    version: int
    min_blocking: str
    block_words: tuple[str, ...]
    pass_severities: frozenset[str]
    optional_missing_gives_warn: bool
    review_unknown_origin: bool
    review_caution: bool
    review_high: bool
    allow_override_block: bool
    allow_override_critical: bool
    human_acknowledge: bool


@dataclass(frozen=True)
class GateInput:
    """What the gate sees. Missing information is represented as missing, never guessed."""

    findings: list[dict[str, Any]]  # id, severity (CRITICAL..INFO)
    checks: dict[str, str]  # mandatory check name -> "done" | "missing"
    origin_known: bool
    review_verdict: str | None  # APPROVE | CAUTION | REJECT | None (no attestation)
    waived_ids: frozenset[str] = frozenset()  # finding ids with a recorded waiver (explained MEDIUM)
    optional_missing: tuple[str, ...] = field(default_factory=tuple)
    # D61: review reasons a person acknowledged, item by item, with an APPROVE of exactly this content
    acknowledged: frozenset[str] = frozenset()


def _bad(detail: str) -> SkillQaError:
    return SkillQaError(SKILLQA_POLICY_INVALID, detail)


def load_policy(path: Path | None = None) -> Policy:
    target = path or DEFAULT_POLICY
    try:
        doc = tomllib.loads(target.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as exc:
        raise _bad(f"cannot read the policy file: {type(exc).__name__}") from exc
    version = doc.get("policy_version")
    if not isinstance(version, int) or isinstance(version, bool) or version < 1:
        raise _bad("policy_version must be a positive integer")
    unknown = set(doc) - set(_SCHEMA) - {"policy_version"}
    if unknown:
        raise _bad("unknown policy section: " + ", ".join(sorted(unknown)))
    for section, keys in _SCHEMA.items():
        values = doc.get(section)
        if not isinstance(values, dict) or set(values) != set(keys):
            raise _bad(f"section [{section}] must have exactly the keys: {', '.join(keys)}")
        for key, kind in keys.items():
            if not isinstance(values[key], kind):
                raise _bad(f"{section}.{key} must be {kind.__name__}")
    blocking, passing, review, override = doc["blocking"], doc["pass"], doc["review"], doc["override"]
    if blocking["min_severity"] not in RANK:
        raise _bad("blocking.min_severity is not a severity")
    words = blocking["id_contains"]
    if not words or not all(isinstance(w, str) and w for w in words):
        raise _bad("blocking.id_contains must be a non-empty list of words")
    allowed = passing["allow_severities"]
    if not all(a in RANK for a in allowed) or any(RANK[a] < RANK["MEDIUM"] for a in allowed):
        raise _bad("pass.allow_severities may only hold MEDIUM, LOW or INFO")
    return Policy(
        version=version,
        min_blocking=blocking["min_severity"],
        block_words=tuple(w.upper() for w in words),
        pass_severities=frozenset(allowed),
        optional_missing_gives_warn=passing["optional_missing_gives_warn"],
        review_unknown_origin=review["unknown_origin"],
        review_caution=review["reviewer_caution"],
        review_high=review["high_finding"],
        allow_override_block=override["allow_block"],
        allow_override_critical=override["allow_critical"],
        human_acknowledge=review["human_acknowledge"],
    )


def _severity(finding: dict[str, Any]) -> str:
    value = finding.get("severity")
    return value if isinstance(value, str) and value in RANK else "HIGH"  # unknown severity is never lowered


def _is_blocker(policy: Policy, severity: str, finding_id: str) -> bool:
    return severity == "CRITICAL" or (RANK[severity] <= RANK[policy.min_blocking] and any(w in finding_id.upper() for w in policy.block_words))


def acknowledgeable(policy: Policy, data: GateInput) -> list[str]:
    """The review reasons a person may lift by acknowledging them (D61). Blocking and critical findings,
    a REJECT and missing mandatory checks are never in this list."""
    if not policy.human_acknowledge:
        return []
    items = ["ORIGIN_UNKNOWN"] if not data.origin_known and policy.review_unknown_origin else []
    if policy.review_high:
        for finding in data.findings:
            severity, fid = _severity(finding), str(finding.get("id", ""))
            if severity == "HIGH" and not _is_blocker(policy, severity, fid):
                items.append(f"HIGH_FINDING:{fid}")
    return sorted(set(items))


def evaluate(policy: Policy, data: GateInput) -> dict[str, Any]:
    reasons: list[str] = []
    mandatory = [{"name": n, "status": "done" if data.checks.get(n) == "done" else "missing"} for n in MANDATORY]
    missing = [m["name"] for m in mandatory if m["status"] == "missing"]
    incomplete = bool(missing)
    sevs = [(_severity(f), str(f.get("id", ""))) for f in data.findings]

    blockers = [fid for sev, fid in sevs if _is_blocker(policy, sev, fid)]
    if blockers:
        reasons += [f"BLOCKING_FINDING:{fid}" for fid in sorted(set(blockers))]
    if data.review_verdict == "REJECT":
        reasons.append("REVIEW_REJECT")
    if reasons:
        return _result(policy, "BLOCK", reasons, incomplete, mandatory, data)

    if incomplete:
        reasons += [f"INCOMPLETE:{n}" for n in missing]
    if data.review_verdict is not None and data.review_verdict not in VERDICTS:
        reasons.append("REVIEW_VERDICT_UNKNOWN")
    if not data.origin_known and policy.review_unknown_origin:
        reasons.append("ORIGIN_UNKNOWN")
    if data.review_verdict == "CAUTION" and policy.review_caution:
        reasons.append("REVIEW_CAUTION")
    if policy.review_high:
        reasons += [f"HIGH_FINDING:{fid}" for sev, fid in sevs if sev == "HIGH"]
    lifted = data.acknowledged & set(acknowledgeable(policy, data)) if data.review_verdict == "APPROVE" else frozenset()
    reasons = [r for r in reasons if r not in lifted]
    if reasons:
        return _result(policy, "REVIEW", reasons, incomplete, mandatory, data)

    unexplained = [fid for sev, fid in sevs if sev == "MEDIUM" and fid not in data.waived_ids]
    reasons += [f"ACKNOWLEDGED:{item}" for item in sorted(lifted)]
    reasons += [f"MEDIUM_FINDING:{fid}" for fid in unexplained]
    reasons += [f"SEVERITY_NOT_ALLOWED:{fid}" for sev, fid in sevs if sev in ("LOW", "INFO") and sev not in policy.pass_severities]
    if policy.optional_missing_gives_warn:
        reasons += [f"OPTIONAL_MISSING:{n}" for n in data.optional_missing]
    return _result(policy, "WARN" if reasons else "PASS", reasons, incomplete, mandatory, data)


def _result(policy: Policy, gate: str, reasons: list[str], incomplete: bool, mandatory: list[dict[str, str]], data: GateInput) -> dict[str, Any]:
    return {
        "gate": gate,
        "policy_version": policy.version,
        "incomplete": incomplete,
        "mandatory_checks": mandatory,
        "optional_missing": list(data.optional_missing),
        "reasons": reasons,
        "repo_verdict": {"PASS": "APPROVE", "WARN": "CAUTION", "REVIEW": "CAUTION", "BLOCK": "REJECT"}[gate],
    }
