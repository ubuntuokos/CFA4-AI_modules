# SPDX-License-Identifier: GPL-3.0-or-later
"""D3a tests: the scanner adapter, with a fake scanner (the real SkillSpector is not needed or run)."""
from __future__ import annotations

import json
import stat
from pathlib import Path

import pytest

from cfa4_devtools.skillqa import SkillQaError, cli
from cfa4_devtools.skillqa import scan as scanmod

GOOD = "---\nname: demo\ndescription: Use when the user asks for a demo skill\nlicense: MIT\n---\n# Demo\n\nDo the demo.\n"
COMPLETE = {"issues": [{"category": "Prompt Injection", "severity": "High", "file": "SKILL.md", "line": 3, "description": "x\x00y", "remediation": "remove"}], "analysis_completeness": {"is_complete": True, "status": "complete"}}


def fake(tmp: Path, body: str) -> Path:
    script = tmp / "skillspector"
    script.write_text("#!/usr/bin/env python3\n" + body)
    script.chmod(script.stat().st_mode | stat.S_IXUSR)
    return script


def writer(doc: object) -> str:
    return f"import sys, json\nout = sys.argv[sys.argv.index('--output') + 1]\nopen(out, 'w').write(json.dumps({doc!r}))\n"


def skill(tmp: Path) -> Path:
    d = tmp / "demo"
    d.mkdir()
    (d / "SKILL.md").write_text(GOOD)
    return d


def test_complete_scan_maps_findings(tmp_path: Path) -> None:
    result = scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, writer(COMPLETE)))
    assert result.coverage == "complete" and not result.incomplete
    f = result.findings[0]
    assert f["severity"] == "HIGH" and f["file"] == "SKILL.md" and f["line"] == 3
    assert "\x00" not in f["rationale"] and f["scanner_version"] == "2.13.7"


@pytest.mark.parametrize(
    "completeness",
    [{"is_complete": False, "status": "partial"}, {"is_complete": True, "status": "partial"}, {"status": "complete"}, {}],
)
def test_partial_or_unknown_is_incomplete(tmp_path: Path, completeness: dict[str, object]) -> None:
    doc = {"issues": [], "analysis_completeness": completeness}
    result = scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, writer(doc)))
    assert result.incomplete and result.coverage != "complete"


def test_complete_with_caveats_is_complete_with_flag(tmp_path: Path) -> None:
    doc = {"issues": [], "analysis_completeness": {"is_complete": True, "status": "complete_with_caveats"}}
    result = scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, writer(doc)))
    assert result.coverage == "complete" and not result.incomplete and result.caveats
    assert "SCAN_CAVEATS" in result.notes and result.to_dict()["caveats"] is True
    plain = scanmod.parse_report(json.dumps({"issues": [], "analysis_completeness": {"is_complete": True, "status": "complete"}}).encode())
    assert plain.caveats is False
    assert scanmod.parse_report(json.dumps({"issues": [], "analysis_completeness": {"is_complete": False, "status": "complete_with_caveats"}}).encode()).incomplete


def test_missing_completeness_is_incomplete_not_error() -> None:
    result = scanmod.parse_report(json.dumps({"issues": []}).encode())
    assert result.incomplete and result.coverage == "none" and "SCAN_COMPLETENESS_UNKNOWN" in result.notes


def test_no_report_is_incomplete_not_success(tmp_path: Path) -> None:
    result = scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, "import sys\nsys.exit(3)\n"))
    assert result.incomplete and result.coverage == "none" and "SCAN_NO_REPORT" in result.notes


@pytest.mark.parametrize("body", ["{not json", "[]", json.dumps({"issues": {}}), json.dumps({"issues": [1], "analysis_completeness": {}})])
def test_invalid_output_is_error(tmp_path: Path, body: str) -> None:
    script = fake(tmp_path, f"import sys\nopen(sys.argv[sys.argv.index('--output') + 1], 'w').write({body!r})\n")
    with pytest.raises(SkillQaError) as info:
        scanmod.run_scan(skill(tmp_path), scanner=script)
    assert info.value.code == "SKILLQA_OUTPUT_INVALID"


def test_oversize_and_too_many_findings(tmp_path: Path) -> None:
    with pytest.raises(SkillQaError) as info:
        scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, writer(COMPLETE)), max_output=10)
    assert info.value.code == "SKILLQA_OUTPUT_INVALID"
    many = {"issues": [{}] * (scanmod.MAX_FINDINGS + 1), "analysis_completeness": {"is_complete": True}}
    with pytest.raises(SkillQaError):
        scanmod.parse_report(json.dumps(many).encode())


def test_timeout_kills_the_process_group(tmp_path: Path) -> None:
    script = fake(tmp_path, "import time\ntime.sleep(30)\n")
    with pytest.raises(SkillQaError) as info:
        scanmod.run_scan(skill(tmp_path), scanner=script, timeout_s=0.5)
    assert info.value.code == "SKILLQA_TIMEOUT"


def test_unknown_severity_is_never_low() -> None:
    doc = {"issues": [{"category": "x", "severity": "weird"}], "analysis_completeness": {"is_complete": True}}
    assert scanmod.parse_report(json.dumps(doc).encode()).findings[0]["severity"] == "MEDIUM"


def test_environment_is_filtered_and_scanner_missing(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("ANTHROPIC_API_KEY", "secret")
    script = fake(tmp_path, "import os, sys, json\nok = 'ANTHROPIC_API_KEY' not in os.environ\n" + "out = sys.argv[sys.argv.index('--output') + 1]\nopen(out, 'w').write(json.dumps({'issues': [] if ok else [{'severity': 'critical'}], 'analysis_completeness': {'is_complete': True}}))\n")
    assert scanmod.run_scan(skill(tmp_path), scanner=script).findings == []
    monkeypatch.setenv("CFA4_SKILLSPECTOR_HOME", str(tmp_path / "nothing"))
    with pytest.raises(SkillQaError) as info:
        scanmod.find_scanner()
    assert info.value.code == "SCANNER_MISSING"


def test_cli_scan_and_security_mode(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    home = tmp_path / "tools"
    cli_path = home / "skillspector" / "2.13.7" / "venv" / "bin"
    cli_path.mkdir(parents=True)
    fake(cli_path, writer(COMPLETE))
    monkeypatch.setenv("CFA4_SKILLSPECTOR_HOME", str(home))
    reg = str(tmp_path / "reg")
    out = cli.run(["scan", str(skill(tmp_path)), "--registry", reg, "--json"])
    assert out["ok"] and out["data"]["scan"]["coverage"] == "complete"
    sha = out["data"]["input_sha256"]
    again = cli.run(["validate", sha, "--mode", "security", "--registry", reg, "--json"])
    assert again["ok"] and again["data"]["scan"]["findings"][0]["severity"] == "HIGH"
    monkeypatch.setenv("CFA4_SKILLSPECTOR_HOME", str(tmp_path / "none"))
    assert cli.run(["scan", sha, "--registry", reg, "--json"])["code"] == "SCANNER_MISSING"


def test_the_missing_scanner_message_names_an_installer_that_exists(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("CFA4_SKILLSPECTOR_HOME", str(tmp_path / "none"))
    with pytest.raises(SkillQaError) as caught:
        scanmod.find_scanner()
    assert scanmod.INSTALLER.is_file() and str(scanmod.INSTALLER) in caught.value.detail
