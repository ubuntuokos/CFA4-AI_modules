# SPDX-License-Identifier: GPL-3.0-or-later
"""D4a tests: the gate truth table, fail-closed behaviour and strict policy loading."""
from __future__ import annotations

from pathlib import Path
from typing import cast

import pytest

from cfa4_devtools.skillqa import SkillQaError
from cfa4_devtools.skillqa.gate import DEFAULT_POLICY, MANDATORY, GateInput, evaluate, load_policy

ALL_DONE = {n: "done" for n in MANDATORY}


def gate(findings: list[dict[str, str]] | None = None, **kw: object) -> dict[str, object]:
    args: dict[str, object] = {"findings": findings or [], "checks": dict(ALL_DONE), "origin_known": True, "review_verdict": "APPROVE"}
    args.update(kw)
    return evaluate(load_policy(), GateInput(**args))  # type: ignore[arg-type]


def f(id: str, severity: str) -> dict[str, str]:
    return {"id": id, "severity": severity}


def test_clean_complete_skill_passes() -> None:
    r = gate([f("META_LICENSE_MISSING", "LOW"), f("META_ALLOWED_TOOLS_DECLARED", "INFO")])
    assert r["gate"] == "PASS" and r["repo_verdict"] == "APPROVE" and r["policy_version"] == 1 and not r["incomplete"]


@pytest.mark.parametrize("missing", MANDATORY)
def test_missing_mandatory_check_is_incomplete_review_never_pass_or_warn(missing: str) -> None:
    checks = dict(ALL_DONE)
    checks[missing] = "missing"
    r = gate(checks=checks)
    assert r["gate"] == "REVIEW" and r["incomplete"] and f"INCOMPLETE:{missing}" in cast(list[str], r["reasons"])
    assert gate(checks={k: v for k, v in ALL_DONE.items() if k != missing})["gate"] == "REVIEW"


def test_no_review_attestation_is_review() -> None:
    checks = {**ALL_DONE, "review": "missing"}
    assert gate(checks=checks, review_verdict=None)["gate"] == "REVIEW"


def test_unexplained_medium_warns_and_waiver_passes() -> None:
    assert gate([f("STR_BROKEN_LINK", "MEDIUM")])["gate"] == "WARN"
    assert gate([f("STR_BROKEN_LINK", "MEDIUM")], waived_ids=frozenset({"STR_BROKEN_LINK"}))["gate"] == "PASS"


def test_high_finding_not_in_blocking_list_needs_review() -> None:
    r = gate([f("META_NAME_MISSING", "HIGH")])
    assert r["gate"] == "REVIEW" and "HIGH_FINDING:META_NAME_MISSING" in cast(list[str], r["reasons"])


@pytest.mark.parametrize("fid", ["SCAN_CREDENTIAL_THEFT", "SCAN_DATA_EXFILTRATION", "SCAN_DESTRUCTIVE_COMMAND", "COMPAT_FORBIDDEN_TOOL", "SCAN_PROMPT_INJECTION"])
def test_blocking_categories_block(fid: str) -> None:
    r = gate([f(fid, "HIGH")])
    assert r["gate"] == "BLOCK" and r["repo_verdict"] == "REJECT"
    assert gate([f(fid, "MEDIUM")])["gate"] == "WARN"  # below the blocking severity


def test_critical_always_blocks_even_when_incomplete() -> None:
    checks = {**ALL_DONE, "scan": "missing"}
    assert gate([f("ANYTHING", "CRITICAL")], checks=checks)["gate"] == "BLOCK"


def test_reviewer_reject_blocks_and_caution_reviews() -> None:
    assert gate(review_verdict="REJECT")["gate"] == "BLOCK"
    assert gate(review_verdict="CAUTION")["gate"] == "REVIEW"
    assert gate(review_verdict="MAYBE")["gate"] == "REVIEW"


def test_unknown_origin_needs_review_and_unknown_severity_is_not_lowered() -> None:
    assert gate(origin_known=False)["gate"] == "REVIEW"
    assert gate([f("X", "weird")])["gate"] == "REVIEW"  # treated as HIGH


def test_optional_missing_is_listed_but_does_not_warn_by_default() -> None:
    r = gate(optional_missing=("tier2", "harness_run"))
    assert r["gate"] == "PASS" and r["optional_missing"] == ["tier2", "harness_run"]


def test_policy_file_is_strict(tmp_path: Path) -> None:
    base = DEFAULT_POLICY.read_text()
    cases = {
        "missing.toml": None,
        "bad_toml.toml": "policy_version = [",
        "no_version.toml": base.replace("policy_version = 1", ""),
        "extra_section.toml": base + "\n[extra]\nx = 1\n",
        "extra_key.toml": base.replace("[override]", "[override]\nallow_all = true"),
        "bad_type.toml": base.replace("allow_block = false", 'allow_block = "no"'),
        "bad_severity.toml": base.replace('min_severity = "HIGH"', 'min_severity = "HUGE"'),
        "pass_high.toml": base.replace('["LOW", "INFO"]', '["HIGH"]'),
        "empty_words.toml": base.replace('id_contains = ["CREDENTIAL", "EXFIL", "DESTRUCT", "FORBIDDEN_TOOL", "PROMPT_INJECTION", "MALICIOUS", "BACKDOOR"]', "id_contains = []"),
    }
    for name, text in cases.items():
        path = tmp_path / name
        if text is not None:
            path.write_text(text)
        with pytest.raises(SkillQaError) as info:
            load_policy(path)
        assert info.value.code == "SKILLQA_POLICY_INVALID", name
    assert load_policy(DEFAULT_POLICY).version == 1


def test_warn_when_policy_makes_optional_missing_a_warning(tmp_path: Path) -> None:
    path = tmp_path / "p.toml"
    path.write_text(DEFAULT_POLICY.read_text().replace("optional_missing_gives_warn = false", "optional_missing_gives_warn = true"))
    r = evaluate(load_policy(path), GateInput([], dict(ALL_DONE), True, "APPROVE", optional_missing=("tier2",)))
    assert r["gate"] == "WARN" and "OPTIONAL_MISSING:tier2" in r["reasons"]
