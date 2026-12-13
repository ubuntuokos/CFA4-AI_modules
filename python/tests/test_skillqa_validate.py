# SPDX-License-Identifier: GPL-3.0-or-later
"""D2 tests: validation engine. Every rule has a positive and a negative case; hostile input never raises."""
from __future__ import annotations

import json
import random
import socket
from pathlib import Path
from typing import Any

import pytest

from cfa4_devtools.skillqa import cli, read_skill
from cfa4_devtools.skillqa.frontmatter import parse_frontmatter
from cfa4_devtools.skillqa.validate import validate

DESC = "Demonstrates the validator. Use when a test needs a good skill."
BODY = "# Demo\n\nStep one: read the file.\nStep two: summarise it for the user.\n"
GOOD = f"---\nname: demo\ndescription: {DESC}\nlicense: MIT\nversion: 1\n---\n{BODY}"


def make(base: Path, text: str = GOOD, **extra: str) -> Path:
    base.mkdir(parents=True, exist_ok=True)
    (base / "SKILL.md").write_text(text, encoding="utf-8")
    for rel, body in extra.items():
        path = base / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body, encoding="utf-8")
    return base


def ids(path: Path, mode: str = "full", **kw: Any) -> set[str]:
    return {f["id"] for f in validate(read_skill(path), mode, dir_name=path.name, **kw)["findings"]}


def codes(path: Path, mode: str = "full") -> set[str]:
    return {f["code"] for f in validate(read_skill(path), mode, dir_name=path.name)["findings"]}


def test_good_skill_has_no_medium_or_higher(tmp_path: Path) -> None:
    result = validate(read_skill(make(tmp_path / "demo")), "full", dir_name="demo")
    bad = [f for f in result["findings"] if f["severity"] in ("CRITICAL", "HIGH", "MEDIUM")]
    assert bad == []
    assert result["rules_version"] == "1" and result["network_used"] is False


def test_runs_without_network(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    def refuse(*a: Any, **k: Any) -> Any:
        raise AssertionError("network access attempted")

    monkeypatch.setattr(socket, "socket", refuse)
    for mode in ("quick", "full", "compat", "revalidate"):
        validate(read_skill(make(tmp_path / mode / "demo")), mode, dir_name="demo")


# ---- front matter parser -------------------------------------------------------------------

def test_parser_reads_supported_subset() -> None:
    fm = parse_frontmatter("---\nname: a\ndescription: 'it''s'\nx: |\n  l1\n  l2\ny: >\n  a\n  b\ntools:\n  - A\n  - B\nz: [p, q]\n---\nbody")
    assert fm.issues == [] and fm.closed
    assert fm.values == {"name": "a", "description": "it's", "x": "l1\nl2", "y": "a b", "tools": ["A", "B"], "z": ["p", "q"]}


@pytest.mark.parametrize("text,code", [
    ("no front matter", "FM_MISSING"),
    ("---\nname: a\n", "FM_UNCLOSED"),
    ("---\nname: a\nname: b\n---\n", "FM_DUPLICATE_KEY"),
    ("---\nname: a\n\tdescription: b\n---\n", "FM_TAB"),
    ("---\nname: &x a\n---\n", "FM_UNSUPPORTED"),
    ("---\nname: *x\n---\n", "FM_UNSUPPORTED"),
    ("---\nname: !!str a\n---\n", "FM_UNSUPPORTED"),
    ("---\nname: {a: b}\n---\n", "FM_UNSUPPORTED"),
    ("---\nname: a: b\n---\n", "FM_UNSUPPORTED"),
    ("---\nname: \"a\\nb\"\n---\n", "FM_UNSUPPORTED"),
    ("---\nname: 'open\n---\n", "FM_UNSUPPORTED"),
    ("---\nouter:\n  inner: 1\n---\n", "FM_UNSUPPORTED"),
    ("---\n" + "k: v\n" * 300 + "---\n", "FM_TOO_LONG"),
])
def test_parser_reports(text: str, code: str) -> None:
    assert code in {i.code for i in parse_frontmatter(text).issues}


def test_parser_never_raises_on_mutations() -> None:
    rng = random.Random(7)
    alphabet = "-:\n \t'\"|>[]{}&*!#\\\r\x00é"
    for _ in range(2000):
        text = "".join(rng.choice(alphabet + "ab") for _ in range(rng.randrange(0, 120)))
        parse_frontmatter(text)
        parse_frontmatter("---\n" + text)
        parse_frontmatter("---\nname: x\n" + text + "\n---\n")


# ---- rules: positive case in the first column, the good skill is the negative ------------------

@pytest.mark.parametrize("rule,text,extra", [
    ("STR001", "", {}),
    ("STR003", GOOD + "[x](missing.md)\n", {}),
    ("STR004", GOOD, {"a.txt": "same", "b.txt": "same"}),
    ("STR005", GOOD, {"plugin.json": "{}"}),
    ("STR007", GOOD, {"empty.txt": ""}),
    ("META001", f"---\ndescription: {DESC}\n---\n{BODY}", {}),
    ("META002", f"---\nname: Bad_Name\ndescription: {DESC}\n---\n{BODY}", {}),
    ("META003", f"---\nname: other\ndescription: {DESC}\nlicense: MIT\n---\n{BODY}", {}),
    ("META004", f"---\nname: demo\n---\n{BODY}", {}),
    ("META005", f"---\nname: demo\ndescription: {'x' * 1100}\n---\n{BODY}", {}),
    ("META006", f"---\nname: demo\ndescription: {DESC}\n---\n{BODY}", {}),
    ("META007", f"---\nname: demo\ndescription: {DESC}\nlicense: MIT\n---\n{BODY}", {}),
    ("META008", GOOD.replace("version: 1", "allowed-tools: Read, Grep"), {}),
    ("FM001", BODY, {}),
    ("FM002", "---\nname: demo\n", {}),
    ("FM003", GOOD.replace("version: 1", "name: again"), {}),
    ("FM005", GOOD.replace("version: 1", "version: &a 1"), {}),
    ("TECH001", GOOD + "line\n" * 600, {}),
    ("TECH002", GOOD.replace(DESC, "Demonstrates the validator and more"), {}),
    ("TECH003", "---\nname: demo\ndescription: " + DESC + "\n---\nshort\n", {}),
    ("TECH004", GOOD + ("This identical instruction line is repeated.\n" * 3), {}),
    ("TECH005", GOOD + "TODO: finish this\n", {}),
    ("COMPAT001", GOOD + "Run powershell now.\n", {}),
    ("COMPAT002", GOOD + "Then curl the file.\n", {}),
    ("COMPAT003", GOOD + "Install with conda install x\n", {}),
    ("COMPAT004", GOOD + "Needs cuda to run.\n", {}),
    ("HAR001", f"---\nname: demo\n---\n{BODY}", {}),
])
def test_rule_fires(tmp_path: Path, rule: str, text: str, extra: dict[str, str]) -> None:
    path = make(tmp_path / "demo", text or "", **extra)
    if rule == "STR001":
        (path / "SKILL.md").write_bytes(b"")
    assert rule in ids(path)


@pytest.mark.parametrize("rule", [
    "STR001", "STR003", "STR004", "STR005", "STR007", "META001", "META002", "META003", "META004", "META005",
    "FM001", "FM002", "FM003", "FM005", "TECH001", "TECH002", "TECH003", "TECH004", "TECH005", "COMPAT001",
    "COMPAT002", "COMPAT003", "COMPAT004", "HAR001",
])
def test_rule_quiet_on_good_skill(tmp_path: Path, rule: str) -> None:
    assert rule not in ids(make(tmp_path / "demo"))


def test_gpu_rule_quiet_with_neutral_path(tmp_path: Path) -> None:
    assert "COMPAT004" not in ids(make(tmp_path / "demo", GOOD + "Use cuda, or the cpu fallback.\n"))


def test_str006_executable_and_severity(tmp_path: Path) -> None:
    path = make(tmp_path / "demo", **{"scripts/run.sh": "echo\n"})
    (path / "scripts/run.sh").chmod(0o755)
    findings = validate(read_skill(path), "quick", dir_name="demo")["findings"]
    sev = {f["severity"] for f in findings if f["id"] == "STR006"}
    assert sev == {"MEDIUM"}
    assert "STR006" not in ids(make(tmp_path / "demo2"))


def test_tech_findings_never_exceed_medium(tmp_path: Path) -> None:
    path = make(tmp_path / "demo", GOOD + "TODO\n" + "x\n" * 700)
    sev = {f["severity"] for f in validate(read_skill(path), "full", dir_name="demo")["findings"] if f["family"] == "TECH"}
    assert sev <= {"MEDIUM", "LOW", "INFO"}


def test_har_is_high_only_for_the_used_harness(tmp_path: Path) -> None:
    path = make(tmp_path / "demo", f"---\nname: demo\n---\n{BODY}")
    result = validate(read_skill(path), "compat", dir_name="demo", harness="claude-code")
    har = {f["severity"] for f in result["findings"] if f["id"] == "HAR001"}
    assert har == {"HIGH", "INFO"}
    assert {r["harness"]: r["status"] for r in result["harness"] if r["status"] == "NOT_LOADED"} == {"claude-code": "NOT_LOADED", "mcp": "NOT_LOADED"}


def test_harness_profile_only_claims_real_paths(tmp_path: Path) -> None:
    result = validate(read_skill(make(tmp_path / "demo")), "compat", dir_name="demo")
    status = {r["harness"]: r["status"] for r in result["harness"]}
    assert status["claude-code"] == status["mcp"] == "LOADABLE"
    assert {status[h] for h in ("codex", "copilot-cli", "hermes", "openclaw", "opencode")} == {"NOT_TESTED"}
    assert status["thinkrail"] == status["pi"] == "UNSUPPORTED"
    broken = validate(read_skill(make(tmp_path / "demo2", f"---\nname: demo2\n---\n{BODY}")), "compat", dir_name="demo2")
    assert {r["harness"]: r["status"] for r in broken["harness"]}["pi"] == "UNSUPPORTED"


# ---- modes and hostile content ----------------------------------------------------------------

def test_modes_select_families(tmp_path: Path) -> None:
    src = read_skill(make(tmp_path / "demo"))
    assert validate(src, "quick")["families"] == ["STR", "META", "FM"]
    assert validate(src, "compat")["families"] == ["COMPAT", "HAR"]
    assert validate(src, "full")["families"] == ["STR", "META", "FM", "TECH", "COMPAT", "HAR"]


def test_hostile_text_is_filtered_in_findings(tmp_path: Path) -> None:
    evil = "x\x1b[31m‮evil" * 3
    path = make(tmp_path / "demo", f"---\nname: {evil}\ndescription: {DESC}\n---\n{BODY}")
    dumped = json.dumps(validate(read_skill(path), "full", dir_name="demo")["findings"])
    assert "\\u001b" not in dumped and "\\u202e" not in dumped


def test_finding_count_is_bounded(tmp_path: Path) -> None:
    files = {f"f{i}.txt": "" for i in range(150)}
    text = "---\n" + "\n".join(["x"] * 150) + "\n---\n"
    result = validate(read_skill(make(tmp_path / "demo", text, **files)), "full", dir_name="demo")
    assert len(result["findings"]) <= 500


# ---- CLI --------------------------------------------------------------------------------------

def run_cli(*argv: str) -> dict[str, Any]:
    return cli.run(list(argv))


def test_cli_validate_path_then_id_and_revalidate(tmp_path: Path) -> None:
    reg = str(tmp_path / "reg")
    skill = make(tmp_path / "demo")
    first = run_cli("validate", str(skill), "--mode", "full", "--registry", reg, "--json")
    assert first["ok"], first
    sha = first["data"]["validation"]["input_sha256"]
    again = run_cli("validate", sha[:12], "--mode", "revalidate", "--registry", reg, "--json")
    assert again["ok"] and again["data"]["validation"]["previous"]["diff"] == {"added": [], "removed": []}
    states = [json.loads(line)["state"] for line in (Path(first["data"]["registry_path"]) / "state.jsonl").read_text().splitlines()]
    assert states == ["imported", "validated", "validated"]
    quick = run_cli("validate", sha, "--mode", "quick", "--registry", reg, "--json")
    assert quick["ok"]
    assert len((Path(first["data"]["registry_path"]) / "state.jsonl").read_text().splitlines()) == 3  # quick is not recorded


def test_cli_executable_bit_survives_registry_copy(tmp_path: Path) -> None:
    reg = str(tmp_path / "reg")
    skill = make(tmp_path / "demo", **{"run.sh": "echo\n"})
    (skill / "run.sh").chmod(0o755)
    imported = run_cli("import", str(skill), "--registry", reg, "--json")
    out = run_cli("validate", imported["data"]["input_sha256"], "--mode", "quick", "--registry", reg, "--json")
    assert "STR006" in {f["id"] for f in out["data"]["validation"]["findings"]}


@pytest.mark.parametrize("target,code", [("zz", "SKILL_UNKNOWN_ID"), ("deadbeef", "SKILL_UNKNOWN_ID"), ("../../etc", "SKILL_UNKNOWN_ID")])
def test_cli_bad_target(tmp_path: Path, target: str, code: str) -> None:
    out = run_cli("validate", target, "--registry", str(tmp_path / "reg"), "--json")
    assert not out["ok"] and out["code"] == code


def test_cli_security_mode_needs_scanner(tmp_path: Path) -> None:
    out = run_cli("validate", str(make(tmp_path / "demo")), "--mode", "security", "--registry", str(tmp_path / "r"), "--json")
    assert not out["ok"] and out["code"] == "SCANNER_MISSING"


def test_cli_bad_mode_is_an_envelope(tmp_path: Path) -> None:
    out = run_cli("validate", "x", "--mode", "nope", "--json")
    assert not out["ok"] and out["code"] == "SKILLQA_BAD_ARGUMENTS"


def test_cli_hostile_skill_gives_code_not_crash(tmp_path: Path) -> None:
    skill = make(tmp_path / "demo")
    (skill / "link").symlink_to("/etc/passwd")
    out = run_cli("validate", str(skill), "--registry", str(tmp_path / "r"), "--json")
    assert not out["ok"] and out["code"] == "SKILL_PATH_ESCAPE"
