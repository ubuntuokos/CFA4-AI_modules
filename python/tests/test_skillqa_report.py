# SPDX-License-Identifier: GPL-3.0-or-later
"""D5 tests: the report against its JSON Schema, hostile text, append-only storage and staleness."""
from __future__ import annotations

import json
import stat
from pathlib import Path
from typing import Any

import pytest

from cfa4_devtools.skillqa import SkillQaError, cli, registry, report
from cfa4_devtools.skillqa.gate import load_policy

SCHEMA = json.loads(Path("docs/development/skillevaluator/schemas/cfa4.skillqa.report.v1.schema.json").read_text())
GOOD = "---\nname: demo\ndescription: Use when the user asks for a demo skill\nlicense: MIT\n---\n# Demo\n"


def check(value: Any, schema: dict[str, Any], where: str = "$") -> None:
    """The subset of JSON Schema the report schema uses (the repo has no jsonschema dependency)."""
    if "const" in schema:
        assert value == schema["const"], where
    if "enum" in schema:
        assert value in schema["enum"], where
    kinds = schema.get("type")
    if kinds:
        names = {"object": dict, "array": list, "string": str, "integer": int, "boolean": bool, "null": type(None)}
        assert any(isinstance(value, names[k]) and not (k == "integer" and isinstance(value, bool)) for k in ([kinds] if isinstance(kinds, str) else kinds)), where
    if isinstance(value, str):
        assert len(value) <= schema.get("maxLength", 10**9), where
        if "pattern" in schema:
            import re

            assert re.search(schema["pattern"], value), where
    if isinstance(value, dict):
        for key in schema.get("required", []):
            assert key in value, f"{where}.{key} missing"
        props = schema.get("properties", {})
        if schema.get("additionalProperties") is False:
            assert set(value) <= set(props), f"{where} has extra keys {set(value) - set(props)}"
        for key, sub in props.items():
            if key in value:
                check(value[key], sub, f"{where}.{key}")
    if isinstance(value, list):
        assert len(value) <= schema.get("maxItems", 10**9), where
        if "items" in schema:
            for i, item in enumerate(value):
                check(item, schema["items"], f"{where}[{i}]")


def make(tmp: Path) -> tuple[str, str, Path]:
    d = tmp / "demo"
    d.mkdir()
    (d / "SKILL.md").write_text(GOOD)
    reg = str(tmp / "reg")
    sha = cli.run(["import", str(d), "--registry", reg, "--origin", "test", "--json"])["data"]["input_sha256"]
    return sha, reg, Path(reg) / sha


def test_report_matches_schema_with_and_without_evidence(tmp_path: Path) -> None:
    sha, reg, directory = make(tmp_path)
    r = cli.run(["report", sha, "--registry", reg, "--json"])
    assert r["ok"]
    check(r["data"]["report"], SCHEMA)
    assert r["data"]["report"]["gate"] == "REVIEW" and r["data"]["report"]["incomplete"]
    registry.record_validation(directory, {"mode": "full", "rules_version": "1", "findings": [], "harness": [{"harness": "claude", "status": "ok"}]})
    registry.record_scan(directory, {"scanner": {"name": "skillspector", "version": "2.13.7"}, "coverage": "complete", "incomplete": False, "findings": [{"id": "SCAN_X", "severity": "LOW", "category": "SCAN", "rationale": "r"}], "notes": []})
    registry.record_review(directory, "dana", "APPROVE", "ok")
    doc = cli.run(["report", sha, "--registry", reg, "--json"])["data"]["report"]
    check(doc, SCHEMA)
    assert doc["gate"] == "PASS" and doc["review"]["verdict"] == "APPROVE" and doc["harness"][0]["harness"] == "claude"


def test_hostile_text_is_limited_and_cleaned(tmp_path: Path) -> None:
    sha, reg, directory = make(tmp_path)
    registry.record_scan(directory, {"scanner": {"name": "s", "version": "1"}, "coverage": "complete", "incomplete": False,
                                     "findings": [{"id": "I\x1b[2J", "severity": "weird", "rationale": "x" * 5000 + "\x00", "file": "a\nb", "line": True}]})
    doc = cli.run(["report", sha, "--registry", reg, "--format", "md", "--json"])["data"]
    f = doc["report"]["findings"][0]
    check(doc["report"], SCHEMA)
    assert f["severity"] == "HIGH" and len(f["rationale"]) == 500 and "\x1b" not in f["id"] and "\n" not in f["file"] and f["line"] is None
    assert "```" not in doc["markdown"] and "\x1b" not in doc["markdown"]


def test_markdown_puts_skill_text_in_code_spans(tmp_path: Path) -> None:
    sha, reg, directory = make(tmp_path)
    registry.record_scan(directory, {"scanner": {}, "coverage": "complete", "incomplete": False,
                                     "findings": [{"id": "SCAN_A", "severity": "LOW", "rationale": "# Heading `x` [link](http://e)"}]})
    md = cli.run(["report", sha, "--registry", reg, "--format", "md", "--json"])["data"]["markdown"]
    assert "`# Heading 'x' [link](http://e)`" in md


def test_reports_are_append_only_and_private(tmp_path: Path) -> None:
    sha, reg, directory = make(tmp_path)
    paths = {cli.run(["report", sha, "--registry", reg, "--json"])["data"]["report_path"] for _ in range(3)}
    assert len(paths) == 3
    for p in paths:
        assert stat.S_IMODE(Path(p).stat().st_mode) == 0o600
    doc = json.loads(Path(sorted(paths)[0]).read_text())
    with pytest.raises(SkillQaError):
        report.store_report(directory, doc)  # same id again: refused, never overwritten


def test_state_log_only_grows(tmp_path: Path) -> None:
    sha, reg, directory = make(tmp_path)
    before = (directory / "state.jsonl").read_text()
    cli.run(["report", sha, "--registry", reg, "--json"])
    assert (directory / "state.jsonl").read_text().startswith(before)


def test_list_stale_reports_missing_and_outdated(tmp_path: Path) -> None:
    sha, reg, directory = make(tmp_path)
    stale = cli.run(["list", "--stale", "--registry", reg, "--json"])["data"]["skills"]
    assert stale[0]["stale_reasons"] == ["NO_REPORT"]
    cli.run(["report", sha, "--registry", reg, "--json"])
    assert cli.run(["list", "--stale", "--registry", reg, "--json"])["data"]["skills"] == []
    latest = sorted((directory / "reports").iterdir())[-1]
    doc = json.loads(latest.read_text())
    doc.update(report_id="r20990101T000000Z-aaaaaa", rules_version="0", policy_version=99)
    doc["scanner"]["version"] = "0.0.1"
    (directory / "reports" / "r20990101T000000Z-aaaaaa.json").write_text(json.dumps(doc))
    reasons = cli.run(["list", "--stale", "--registry", reg, "--json"])["data"]["skills"][0]["stale_reasons"]
    assert set(reasons) == {"RULES_VERSION_CHANGED", "POLICY_VERSION_CHANGED", "SCANNER_VERSION_CHANGED"}
    assert load_policy().version != 99
