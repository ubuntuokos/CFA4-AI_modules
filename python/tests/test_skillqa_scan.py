# SPDX-License-Identifier: GPL-3.0-or-later
"""D3a tests: the scanner adapter, with a fake scanner (the real SkillSpector is not needed or run)."""
from __future__ import annotations

import json
import subprocess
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
    result = scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, writer(COMPLETE)), confine=False)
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
    result = scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, writer(doc)), confine=False)
    assert result.incomplete and result.coverage != "complete"


def test_complete_with_caveats_is_complete_with_flag(tmp_path: Path) -> None:
    doc = {"issues": [], "analysis_completeness": {"is_complete": True, "status": "complete_with_caveats"}}
    result = scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, writer(doc)), confine=False)
    assert result.coverage == "complete" and not result.incomplete and result.caveats
    assert "SCAN_CAVEATS" in result.notes and result.to_dict()["caveats"] is True
    plain = scanmod.parse_report(json.dumps({"issues": [], "analysis_completeness": {"is_complete": True, "status": "complete"}}).encode())
    assert plain.caveats is False
    assert scanmod.parse_report(json.dumps({"issues": [], "analysis_completeness": {"is_complete": False, "status": "complete_with_caveats"}}).encode()).incomplete


def test_missing_completeness_is_incomplete_not_error() -> None:
    result = scanmod.parse_report(json.dumps({"issues": []}).encode())
    assert result.incomplete and result.coverage == "none" and "SCAN_COMPLETENESS_UNKNOWN" in result.notes


def test_no_report_is_incomplete_not_success(tmp_path: Path) -> None:
    result = scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, "import sys\nsys.exit(3)\n"), confine=False)
    assert result.incomplete and result.coverage == "none" and "SCAN_NO_REPORT" in result.notes


@pytest.mark.parametrize("body", ["{not json", "[]", json.dumps({"issues": {}}), json.dumps({"issues": [1], "analysis_completeness": {}})])
def test_invalid_output_is_error(tmp_path: Path, body: str) -> None:
    script = fake(tmp_path, f"import sys\nopen(sys.argv[sys.argv.index('--output') + 1], 'w').write({body!r})\n")
    with pytest.raises(SkillQaError) as info:
        scanmod.run_scan(skill(tmp_path), scanner=script, confine=False)
    assert info.value.code == "SKILLQA_OUTPUT_INVALID"


def test_oversize_and_too_many_findings(tmp_path: Path) -> None:
    with pytest.raises(SkillQaError) as info:
        scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, writer(COMPLETE)), max_output=10, confine=False)
    assert info.value.code == "SKILLQA_OUTPUT_INVALID"
    many = {"issues": [{}] * (scanmod.MAX_FINDINGS + 1), "analysis_completeness": {"is_complete": True}}
    with pytest.raises(SkillQaError):
        scanmod.parse_report(json.dumps(many).encode())


def test_timeout_kills_the_process_group(tmp_path: Path) -> None:
    script = fake(tmp_path, "import time\ntime.sleep(30)\n")
    with pytest.raises(SkillQaError) as info:
        scanmod.run_scan(skill(tmp_path), scanner=script, timeout_s=0.5, confine=False)
    assert info.value.code == "SKILLQA_TIMEOUT"


def test_unknown_severity_is_never_low() -> None:
    doc = {"issues": [{"category": "x", "severity": "weird"}], "analysis_completeness": {"is_complete": True}}
    assert scanmod.parse_report(json.dumps(doc).encode()).findings[0]["severity"] == "MEDIUM"


def test_environment_is_filtered_and_scanner_missing(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("ANTHROPIC_API_KEY", "secret")
    script = fake(tmp_path, "import os, sys, json\nok = 'ANTHROPIC_API_KEY' not in os.environ\n" + "out = sys.argv[sys.argv.index('--output') + 1]\nopen(out, 'w').write(json.dumps({'issues': [] if ok else [{'severity': 'critical'}], 'analysis_completeness': {'is_complete': True}}))\n")
    assert scanmod.run_scan(skill(tmp_path), scanner=script, confine=False).findings == []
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
    launcher_dir = tmp_path / "launcher"
    launcher_dir.mkdir()
    monkeypatch.setenv("CFA4_SKILLSCAN_LAUNCHER", str(fake_launcher(launcher_dir, pass_through(None))))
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


def fake_launcher(tmp: Path, body: str) -> Path:
    path = tmp / "cfa4-skillscan-launch"
    path.write_text("#!/usr/bin/env python3\n" + body)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return path


def pass_through(log: Path | None) -> str:
    """A launcher stand-in: records the options before ``--`` (when asked) and starts the scanner."""
    record = f"open({str(log)!r}, 'w').write(json.dumps(a[:i]))\n" if log else ""
    return "import os, sys, json\na = sys.argv[1:]\ni = a.index('--')\n" + record + "os.execv(a[i + 1], a[i + 1:])\n"


def test_the_scanner_starts_only_through_the_launcher_with_its_narrow_paths(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    log = tmp_path / "launch.json"
    scanner = fake(tmp_path, writer(COMPLETE))
    result = scanmod.run_scan(skill(tmp_path), scanner=scanner, launcher=fake_launcher(tmp_path, pass_through(log)))
    assert result.coverage == "complete" and not result.incomplete
    argv = json.loads(log.read_text())
    reads = [argv[i + 1] for i, a in enumerate(argv) if a == "--read"]
    assert str((tmp_path / "demo").resolve()) in reads and len(reads) == 2, "the skill folder and the scanner's own folder only"
    assert str(scanner.resolve()) in [argv[i + 1] for i, a in enumerate(argv) if a == "--exec"]
    work = argv[argv.index("--work") + 1]
    assert Path(work).name.startswith("skillqa-scan-")


def test_without_a_launcher_the_scanner_is_not_started(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    started = tmp_path / "started"
    scanner = fake(tmp_path, f"open({str(started)!r}, 'w').write('x')\n")
    monkeypatch.setenv("CFA4_SKILLSCAN_LAUNCHER", str(tmp_path / "missing"))
    monkeypatch.setattr(scanmod, "_ROOT", tmp_path / "no-root")
    result = scanmod.run_scan(skill(tmp_path), scanner=scanner)
    assert result.incomplete and result.coverage == "none" and result.notes == ["SCAN_UNCONFINED"]
    assert not started.exists(), "never run outside the sandbox"


def test_a_launcher_that_cannot_confine_means_incomplete(tmp_path: Path) -> None:
    refuse = fake_launcher(tmp_path, "print('{\"ok\":false,\"error\":\"no landlock\"}')\nraise SystemExit(2)\n")
    result = scanmod.run_scan(skill(tmp_path), scanner=fake(tmp_path, writer(COMPLETE)), launcher=refuse)
    assert result.incomplete and result.notes == ["SCAN_UNCONFINED"]


def test_the_real_launcher_confines_a_venv_style_scanner(tmp_path: Path) -> None:
    """The scanner runs through the real launcher: it reads its skill and writes its report, and cannot read the home folder."""
    import os
    import sys

    launcher = Path(__file__).resolve().parents[2] / "target" / "release" / scanmod.LAUNCHER_NAME
    if not launcher.is_file():
        pytest.skip("cfa4-skillscan-launch is not built (cargo build --release -p cfa4-sandbox)")
    probe = subprocess.run([str(launcher), "--work", str(tmp_path), "--", sys.executable, "-c", "pass"], capture_output=True, check=False)
    if probe.returncode == 2 and b"cannot confine" in probe.stdout:
        pytest.skip("this kernel cannot confine (no Landlock)")
    secret = tmp_path / "home" / "secret.txt"
    secret.parent.mkdir()
    secret.write_text("x")
    bin_dir = tmp_path / "tools" / "skillspector" / scanmod.SCANNER_VERSION / "venv" / "bin"
    bin_dir.mkdir(parents=True)
    (bin_dir / "python").symlink_to(sys.executable)
    body = (
        f"#!{bin_dir / 'python'}\n"
        "import sys, json, socket\n"
        f"leaked = False\n"
        f"try:\n    open({str(secret)!r}).read(); leaked = True\nexcept OSError:\n    pass\n"
        "try:\n    socket.socket(socket.AF_INET, socket.SOCK_STREAM); leaked = True\nexcept OSError:\n    pass\n"
        "out = sys.argv[sys.argv.index('--output') + 1]\n"
        "issues = [{'severity': 'critical', 'category': 'escape'}] if leaked else []\n"
        "open(out, 'w').write(json.dumps({'issues': issues, 'analysis_completeness': {'is_complete': True}}))\n"
    )
    scanner = bin_dir / "skillspector"
    scanner.write_text(body)
    scanner.chmod(scanner.stat().st_mode | stat.S_IXUSR)
    assert os.access(scanner, os.X_OK)
    result = scanmod.run_scan(skill(tmp_path), scanner=scanner, launcher=launcher)
    assert result.coverage == "complete" and result.findings == [], result.notes


def test_an_installed_tree_finds_the_launcher_in_the_prefix_bin(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    prefix = tmp_path / "usr"
    (prefix / "bin").mkdir(parents=True)
    launcher = prefix / "bin" / scanmod.LAUNCHER_NAME
    launcher.write_text("#!/bin/sh\n")
    launcher.chmod(0o755)
    monkeypatch.delenv("CFA4_SKILLSCAN_LAUNCHER", raising=False)
    monkeypatch.setattr(scanmod, "_ROOT", prefix / "lib" / "cfa4")
    assert scanmod.find_launcher() == launcher
    monkeypatch.setattr(scanmod, "_ROOT", tmp_path / "checkout")  # a checkout never looks in a sibling bin
    assert scanmod.find_launcher() is None
