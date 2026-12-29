# SPDX-License-Identifier: GPL-3.0-or-later
"""SM-2 tests: the difference to the version of the same name, one active per name, going back."""
from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest

from cfa4_devtools.skillqa import audit, cli, registry, report

from test_skillqa_report import SCHEMA, check


class Sink:
    def record(self, *args: Any) -> None:
        pass


@pytest.fixture(autouse=True)
def sink(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(audit, "default_sink", lambda: Sink())


def skill(tmp: Path, folder: str, tools: str, files: dict[str, str]) -> tuple[str, str, Path]:
    d = tmp / folder
    d.mkdir()
    (d / "SKILL.md").write_text(f"---\nname: demo\ndescription: Use when the user asks for a demo skill\nlicense: MIT\nallowed-tools: {tools}\n---\n# Demo\n")
    for name, text in files.items():
        (d / name).write_text(text)
    reg = str(tmp / "reg")
    sha = cli.run(["import", str(d), "--registry", reg, "--origin", "test", "--json"])["data"]["input_sha256"]
    return sha, reg, Path(reg) / sha


def run(sha: str, reg: str, *args: str) -> dict[str, Any]:
    return cli.run([args[0], sha, "--registry", reg, *args[1:], "--json"])


def approve(sha: str, reg: str) -> None:
    directory = Path(reg) / sha
    registry.record_validation(directory, {"mode": "full", "rules_version": "x", "findings": []})
    registry.record_scan(directory, {"coverage": "complete", "incomplete": False, "findings": []})
    registry.record_review(directory, "dana", "APPROVE", "read it")
    assert run(sha, reg, "gate")["data"]["state"] == "approved"


def test_the_report_shows_what_differs(tmp_path: Path) -> None:
    old, reg, _ = skill(tmp_path, "v1", "Read, Bash(git log:*)", {"a.txt": "1", "gone.txt": "x"})
    first = run(old, reg, "report")["data"]["report"]
    assert first["previous"] is None
    new, _, directory = skill(tmp_path, "v2", "Read Write", {"a.txt": "2", "new.txt": "y"})
    registry.record_scan(directory, {"coverage": "complete", "incomplete": False, "findings": [{"id": "SCAN_X", "severity": "HIGH", "file": "new.txt"}]})
    doc = run(new, reg, "report", "--format", "md")["data"]
    previous = doc["report"]["previous"]
    check(doc["report"], SCHEMA)
    assert previous["input_sha256"] == old
    assert previous["files"] == {"added": ["new.txt"], "removed": ["gone.txt"], "modified": ["SKILL.md", "a.txt"]}
    assert previous["allowed_tools"] == {"added": ["Write"], "removed": ["Bash(git log:*)"]}
    assert previous["findings"]["new"] == [{"id": "SCAN_X", "severity": "HIGH", "file": "new.txt"}]
    assert "## Compared with the previous version" in doc["markdown"]


def test_one_active_version_per_name_and_going_back(tmp_path: Path) -> None:
    project = tmp_path / "proj"
    project.mkdir()
    old, reg, _ = skill(tmp_path, "v1", "Read", {})
    new, _, _ = skill(tmp_path, "v2", "Read", {"new.txt": "y"})
    install = ("harness-install", "--scope", "project", "--project-dir", str(project), "--no-dry-run", "--confirm")
    dest = project / ".claude" / "skills" / "demo"
    approve(old, reg)
    assert run(old, reg, "activate", "--confirm")["data"]["deactivated"] == []
    assert run(old, reg, *install)["ok"]
    approve(new, reg)
    r = run(new, reg, "activate", "--confirm")["data"]
    assert [x["input_sha256"] for x in r["deactivated"]] == [old] and r["deactivated"][0]["removed"] == [str(dest)]
    assert not dest.exists()
    # going back: the three usual steps on the older entry
    assert run(old, reg, "gate")["data"]["state"] == "approved"
    assert [x["input_sha256"] for x in run(old, reg, "activate", "--confirm")["data"]["deactivated"]] == [new]
    assert run(old, reg, *install)["ok"] and dest.is_dir()


def test_a_refused_activation_leaves_the_active_version(tmp_path: Path) -> None:
    old, reg, directory = skill(tmp_path, "v1", "Read", {})
    new, _, _ = skill(tmp_path, "v2", "Read", {"new.txt": "y"})
    approve(old, reg)
    assert run(old, reg, "activate", "--confirm")["ok"]
    assert run(new, reg, "activate", "--confirm")["code"] == "SKILL_BAD_TRANSITION"
    assert registry.read_states(directory)[-1]["state"] == "active"


def test_an_early_report_does_not_block_a_later_approval(tmp_path: Path) -> None:
    sha, reg, directory = skill(tmp_path, "v1", "Read", {})
    assert run(sha, reg, "report")["data"]["report"]["gate"] != "PASS"  # nothing was checked yet
    approve(sha, reg)
    done = run(sha, reg, "activate", "--confirm")["data"]
    newest = report.latest_report(directory)
    assert newest is not None
    assert (newest["report_id"], newest["gate"], newest["state"]) == (done["report_id"], "PASS", "active")
