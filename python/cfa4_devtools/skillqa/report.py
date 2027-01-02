# SPDX-License-Identifier: GPL-3.0-or-later
"""Report (D5): ``cfa4.skillqa.report/1``, Markdown rendering, ``reports/<report_id>.json`` and staleness.

Hostile-data rule: every text that came from the skill or the scanner is length-limited and stripped of control
characters before it is written; the Markdown rendering puts such text in code spans, never as formatting.
"""
from __future__ import annotations

import json
import os
import re
import secrets
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from . import lifecycle, previous, registry
from .errors import SKILL_IO_ERROR, SkillQaError
from .gate import Policy, evaluate
from .scan import SCANNER_VERSION
from .validate import RULES_VERSION

REPORT_SCHEMA = "cfa4.skillqa.report/1"
REPORTS_DIR = "reports"
MAX_FINDINGS = 2500
MAX_TEXT = 500
_CONTROL = re.compile(r"[\x00-\x1f\x7f-\x9f‪-‮⁦-⁩]")
_REPORT_ID = re.compile(r"^r[0-9]{8}T[0-9]{6}Z-[0-9a-f]{6}$")
_SEVERITIES = ("CRITICAL", "HIGH", "MEDIUM", "LOW", "INFO")


def _text(value: Any, limit: int = MAX_TEXT) -> str | None:
    if value is None:
        return None
    return _CONTROL.sub("?", str(value))[:limit]


def _finding(raw: dict[str, Any]) -> dict[str, Any]:
    severity = raw.get("severity")
    line = raw.get("line")
    return {
        "id": _text(raw.get("id"), 120) or "UNKNOWN",
        "category": _text(raw.get("category") or raw.get("family"), 80) or "UNKNOWN",
        "severity": severity if severity in _SEVERITIES else "HIGH",  # an unknown severity is never lowered
        "file": _text(raw.get("file"), 300),
        "line": line if isinstance(line, int) and not isinstance(line, bool) else None,
        "rationale": _text(raw.get("rationale")) or "",
        "risk": _text(raw.get("risk") or raw.get("evidence")),
        "fix": _text(raw.get("fix")),
        "scanner": _text(raw.get("scanner"), 80),
        "scanner_version": _text(raw.get("scanner_version"), 40),
    }


def build_report(directory: Path, policy: Policy) -> dict[str, Any]:
    evidence = lifecycle.gather(directory)
    verdict = evaluate(policy, evidence)
    validation = registry.last_validation(directory) or {}
    scan = registry.last_scan(directory) or {}
    review = registry.last_review(directory)
    now = datetime.now(UTC).replace(microsecond=0)
    # "newest" is decided by the id, whose time has whole seconds: a new report must sort after the stored ones
    stored = latest_report(directory)
    last = _REPORT_ID.match(str(stored.get("report_id"))) if stored else None
    if last:
        now = max(now, datetime.strptime(last.group(0)[1:17], "%Y%m%dT%H%M%SZ").replace(tzinfo=UTC) + timedelta(seconds=1))
    raw_scanner = scan.get("scanner")
    scanner: dict[str, Any] = raw_scanner if isinstance(raw_scanner, dict) else {}
    notes = [n for n in (_text(x, 200) for x in scan.get("notes", []) if isinstance(x, str)) if n]
    if scan and not scanner.get("version"):
        notes.append("SCANNER_VERSION_UNKNOWN")
    findings = [_finding(f) for f in evidence.findings[:MAX_FINDINGS]]
    if len(evidence.findings) > MAX_FINDINGS:
        notes.append("FINDINGS_TRUNCATED")
    harness = validation.get("harness")
    return {
        "schema": REPORT_SCHEMA,
        "report_id": f"r{now.strftime('%Y%m%dT%H%M%SZ')}-{secrets.token_hex(3)}",
        "input_sha256": directory.name,
        "origin": registry.manifest(directory).get("origin"),
        "created_at": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "policy_version": policy.version,
        "rules_version": str(validation.get("rules_version") or RULES_VERSION),
        "scanner": {
            "name": _text(scanner.get("name"), 80),
            "version": _text(scanner.get("version"), 40),
            "commit_or_wheel_sha256": _text(scanner.get("commit_or_wheel_sha256"), 80),
        },
        "coverage": scan.get("coverage") if scan.get("coverage") in ("complete", "partial", "none") else "none",
        "incomplete": verdict["incomplete"],
        "mandatory_checks": verdict["mandatory_checks"],
        "review": None
        if review is None
        else {k: _text(review.get(k), 2000) or "" for k in ("reviewer", "verdict", "note", "at")},
        "override_allowed": policy.allow_override_block,
        "findings": findings,
        "harness": harness if isinstance(harness, list) else [],
        "gate": verdict["gate"],
        "state": lifecycle.current_state(directory),
        "notes": notes,
        "previous": previous.compare(directory),
    }


def store_report(directory: Path, report: dict[str, Any]) -> Path:
    """Append ``reports/<report_id>.json``; never overwrites (exclusive create)."""
    target_dir = directory / REPORTS_DIR
    try:
        target_dir.mkdir(mode=0o700, exist_ok=True)
        path = target_dir / f"{report['report_id']}.json"
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_CLOEXEC, 0o600)
        try:
            os.write(fd, (json.dumps(report, indent=2, sort_keys=True, ensure_ascii=True) + "\n").encode("ascii"))
            os.fsync(fd)
        finally:
            os.close(fd)
    except OSError as exc:
        raise SkillQaError(SKILL_IO_ERROR, f"cannot store the report: {exc.strerror}") from exc
    return path


def latest_report(directory: Path) -> dict[str, Any] | None:
    try:
        names = sorted(p.name for p in (directory / REPORTS_DIR).iterdir() if p.name.endswith(".json") and _REPORT_ID.match(p.name[:-5]))
    except OSError:
        return None
    for name in reversed(names):
        try:
            value = json.loads((directory / REPORTS_DIR / name).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if isinstance(value, dict):
            return value
    return None


def stale_reasons(report: dict[str, Any] | None, policy: Policy) -> list[str]:
    """Why a stored report no longer reflects the current rules (D5 triggers). Empty = up to date."""
    if report is None:
        return ["NO_REPORT"]
    reasons = []
    if report.get("rules_version") != RULES_VERSION:
        reasons.append("RULES_VERSION_CHANGED")
    if report.get("policy_version") != policy.version:
        reasons.append("POLICY_VERSION_CHANGED")
    raw_scanner = report.get("scanner")
    scanner: dict[str, Any] = raw_scanner if isinstance(raw_scanner, dict) else {}
    if scanner.get("version") not in (None, SCANNER_VERSION):
        reasons.append("SCANNER_VERSION_CHANGED")
    return reasons


def _code(value: Any) -> str:
    return "`" + str(value if value is not None else "-").replace("`", "'").replace("\n", " ") + "`"


def render_markdown(report: dict[str, Any]) -> str:
    """Markdown from the report only. Text of skill origin sits in code spans."""
    lines = [
        f"# Skill QA report {report['report_id']}",
        "",
        f"- Gate: **{report['gate']}**, state: {_code(report['state'])}",
        f"- Content: {_code(report['input_sha256'])}",
        f"- Created: {report['created_at']}, policy {report['policy_version']}, rules {_code(report['rules_version'])}",
        f"- Scanner: {_code(report['scanner'].get('name'))} {_code(report['scanner'].get('version'))}, coverage {report['coverage']}",
        "",
        "## Mandatory checks",
        "",
    ]
    lines += [f"- {c['name']}: {c['status']}" for c in report["mandatory_checks"]]
    review = report["review"]
    lines += ["", "## Review", "", "none" if review is None else f"{_code(review['verdict'])} by {_code(review['reviewer'])}: {_code(review['note'])}"]
    lines += ["", f"## Findings ({len(report['findings'])})", ""]
    for f in report["findings"]:
        where = f"{f['file']}:{f['line']}" if f["line"] is not None else f["file"]
        lines.append(f"- **{f['severity']}** {_code(f['id'])} at {_code(where)}: {_code(f['rationale'])}")
        if f["fix"]:
            lines.append(f"  - fix: {_code(f['fix'])}")
    if report["notes"]:
        lines += ["", "## Notes", ""] + [f"- {_code(n)}" for n in report["notes"]]
    old = report.get("previous")
    if old:
        lines += ["", "## Compared with the previous version", "", f"- Content: {_code(old['input_sha256'])}, state: {_code(old['state'])}"]
        rows = [(f"files {k}", v) for k, v in old["files"].items()]
        rows += [(f"allowed tools {k}", v) for k, v in old["allowed_tools"].items()]
        rows += [("new executables", old["new_executables"])]
        rows += [(f"findings {k}", [f"{f['severity']} {f['id']} {f['file']}" for f in v]) for k, v in old["findings"].items()]
        lines += [f"- {label}: {', '.join(_code(x) for x in values)}" for label, values in rows if values]
    return "\n".join(lines) + "\n"
