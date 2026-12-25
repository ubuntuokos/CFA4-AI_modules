# SPDX-License-Identifier: GPL-3.0-or-later
"""P4b tests: `skill.harness.install` / `skill.harness.uninstall` (plan chapter 23): dry run default, gate, paths, hash, log."""
from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest

from cfa4_devtools.skillqa import SkillQaError, audit, cli, harness_install, registry

GOOD = "---\nname: demo\ndescription: Use when the user asks for a demo skill\nlicense: MIT\n---\n# Demo\n"


class Sink:
    def __init__(self) -> None:
        self.events: list[tuple[str, dict[str, Any]]] = []

    def record(self, action: str, input_sha256: str, actor_kind: str, outcome: str, change: dict[str, Any], reason_code: str | None) -> None:
        self.events.append((action, change))


@pytest.fixture
def sink(monkeypatch: pytest.MonkeyPatch) -> Sink:
    s = Sink()
    monkeypatch.setattr(audit, "default_sink", lambda: s)
    return s


@pytest.fixture
def project(tmp_path: Path) -> Path:
    p = tmp_path / "proj"
    p.mkdir()
    return p


def approved(tmp: Path) -> tuple[str, str, Path]:
    d = tmp / "demo"
    d.mkdir()
    (d / "SKILL.md").write_text(GOOD)
    (d / "notes.txt").write_text("hello")
    reg = str(tmp / "reg")
    sha = cli.run(["import", str(d), "--registry", reg, "--origin", "test", "--json"])["data"]["input_sha256"]
    directory = Path(reg) / sha
    registry.record_validation(directory, {"mode": "full", "rules_version": "x", "findings": []})
    registry.record_scan(directory, {"coverage": "complete", "incomplete": False, "findings": []})
    registry.record_review(directory, "dana", "APPROVE", "read it")
    assert cli.run(["gate", sha, "--registry", reg, "--json"])["data"]["state"] == "approved"
    return sha, reg, directory


def inst(verb: str, sha: str, reg: str, project: Path, *extra: str) -> dict[str, Any]:
    return cli.run([verb, sha, "--registry", reg, "--scope", "project", "--project-dir", str(project), *extra, "--json"])


def test_dry_run_is_the_default_and_writes_nothing(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, _ = approved(tmp_path)
    r = inst("harness-install", sha, reg, project)
    assert r["ok"] and r["data"]["dry_run"] is True and r["data"]["written"] is False
    assert r["data"]["files"] == ["SKILL.md", "notes.txt"] and r["data"]["target"].endswith(".claude/skills/demo")
    assert not (project / ".claude").exists()
    assert sink.events[-1][0] == "skill.harness.install_dry_run"


def test_real_install_needs_confirm(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, _ = approved(tmp_path)
    assert inst("harness-install", sha, reg, project, "--no-dry-run")["code"] == "SKILL_CONFIRM_REQUIRED"
    assert not (project / ".claude").exists()


def test_install_copies_plain_files_and_logs(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, directory = approved(tmp_path)
    r = inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm")
    assert r["ok"] and r["data"]["written"] is True
    dest = project / ".claude" / "skills" / "demo"
    assert (dest / "SKILL.md").read_text() == GOOD and (dest / "notes.txt").read_text() == "hello"
    assert all(not f.is_symlink() and (f.stat().st_mode & 0o111) == 0 for f in dest.iterdir())
    assert not [p for p in dest.parent.iterdir() if p.name.startswith(".cfa4-")]
    assert sink.events[-1][0] == "skill.harness.installed"
    assert (directory / "installs.jsonl").read_text().count('"action": "install"') == 1


def test_existing_skill_is_not_overwritten_without_the_switch(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, _ = approved(tmp_path)
    dest = project / ".claude" / "skills" / "demo"
    dest.mkdir(parents=True)
    (dest / "SKILL.md").write_text("mine")
    assert inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm")["code"] == "INSTALL_EXISTS"
    assert (dest / "SKILL.md").read_text() == "mine"
    assert inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm", "--overwrite")["ok"]
    assert (dest / "SKILL.md").read_text() == GOOD


def test_a_skill_that_did_not_pass_is_refused(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, directory = approved(tmp_path)
    registry.append_lifecycle(directory, "quarantined", actor_kind="agent", reason="x")
    assert inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm")["code"] == "INSTALL_NOT_APPROVED"
    assert not (project / ".claude").exists()


def test_override_activated_skill_is_refused(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, directory = approved(tmp_path)
    registry.append_lifecycle(directory, "active", actor_kind="os_user", override_reason="because")
    assert inst("harness-install", sha, reg, project)["code"] == "INSTALL_NOT_APPROVED"


@pytest.mark.parametrize("harness", ["codex", "thinkrail", "mcp", "nope"])
def test_untested_or_unsupported_harness_is_refused(tmp_path: Path, project: Path, sink: Sink, harness: str) -> None:
    sha, reg, _ = approved(tmp_path)
    assert inst("harness-install", sha, reg, project, "--harness", harness)["code"] == "INSTALL_TARGET_UNSUPPORTED"


def test_path_escape_is_refused(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, _ = approved(tmp_path)
    assert cli.run(["harness-install", sha, "--registry", reg, "--scope", "project", "--project-dir", "relative", "--json"])["code"] == "INSTALL_PATH_ESCAPE"
    assert cli.run(["harness-install", sha, "--registry", reg, "--scope", "project", "--project-dir", f"{project}/../proj", "--json"])["code"] == "INSTALL_PATH_ESCAPE"
    outside = tmp_path / "outside"
    outside.mkdir()
    (project / ".claude").mkdir()
    (project / ".claude" / "skills").symlink_to(outside)
    assert inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm")["code"] == "INSTALL_PATH_ESCAPE"
    assert list(outside.iterdir()) == []
    for bad in ("../x", "a/b", ".hidden", "A B"):
        with pytest.raises(SkillQaError) as err:
            harness_install._safe_destination(project, bad)
        assert err.value.code == "INSTALL_PATH_ESCAPE"


def test_changed_registry_copy_stops_the_install(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, directory = approved(tmp_path)
    (directory / "source" / "notes.txt").write_text("tampered")
    assert inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm")["code"] == "INSTALL_HASH_MISMATCH"
    assert not (project / ".claude").exists()


def test_uninstall_removes_only_what_we_installed(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, _ = approved(tmp_path)
    foreign = project / ".claude" / "skills" / "demo"
    foreign.mkdir(parents=True)
    (foreign / "SKILL.md").write_text(GOOD)
    assert inst("harness-uninstall", sha, reg, project, "--no-dry-run", "--confirm")["code"] == "UNINSTALL_NOT_OURS"
    assert foreign.exists()
    assert inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm", "--overwrite")["ok"]
    dry = inst("harness-uninstall", sha, reg, project)
    assert dry["ok"] and dry["data"]["written"] is False and foreign.exists()
    assert inst("harness-uninstall", sha, reg, project, "--no-dry-run")["code"] == "SKILL_CONFIRM_REQUIRED"
    assert inst("harness-uninstall", sha, reg, project, "--no-dry-run", "--confirm")["ok"]
    assert not foreign.exists()
    assert inst("harness-uninstall", sha, reg, project, "--no-dry-run", "--confirm")["code"] == "UNINSTALL_NOT_OURS"


def test_a_changed_install_is_not_removed(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, _ = approved(tmp_path)
    inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm")
    dest = project / ".claude" / "skills" / "demo"
    (dest / "notes.txt").write_text("edited by hand")
    assert inst("harness-uninstall", sha, reg, project, "--no-dry-run", "--confirm")["code"] == "INSTALL_HASH_MISMATCH"
    assert dest.exists()


def test_every_step_is_audited_and_a_dead_audit_changes_nothing(tmp_path: Path, project: Path, sink: Sink, monkeypatch: pytest.MonkeyPatch) -> None:
    sha, reg, _ = approved(tmp_path)
    inst("harness-install", sha, reg, project)
    inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm")
    inst("harness-uninstall", sha, reg, project)
    inst("harness-uninstall", sha, reg, project, "--no-dry-run", "--confirm")
    assert [e[0] for e in sink.events if e[0].startswith("skill.harness")] == [
        "skill.harness.install_dry_run", "skill.harness.installed", "skill.harness.uninstall_dry_run", "skill.harness.uninstalled",
    ]

    def dead() -> Any:
        raise SkillQaError("AUDIT_UNAVAILABLE", "down")

    monkeypatch.setattr(audit, "default_sink", dead)
    assert inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm")["code"] == "AUDIT_UNAVAILABLE"
    assert not (project / ".claude" / "skills" / "demo").exists()


def life(sha: str, reg: str, *args: str) -> dict[str, Any]:
    return cli.run([args[0], sha, "--registry", reg, *args[1:], "--json"])


def installed(tmp_path: Path, project: Path) -> tuple[str, str, Path, Path]:
    sha, reg, directory = approved(tmp_path)
    assert inst("harness-install", sha, reg, project, "--no-dry-run", "--confirm")["ok"]
    return sha, reg, directory, project / ".claude" / "skills" / "demo"


def statuses(sha: str, reg: str) -> list[str]:
    return [r["status"] for r in life(sha, reg, "installs")["data"]["installs"]]


def test_quarantine_removes_the_intact_copy(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, _, dest = installed(tmp_path, project)
    r = life(sha, reg, "quarantine", "--reason", "suspicious")
    assert r["ok"] and r["data"]["removed"] == [str(dest)] and r["data"]["left_behind"] == []
    assert not dest.exists() and statuses(sha, reg) == []
    assert sink.events[-1][0] == "skill.harness.uninstalled"


def test_deactivate_removes_the_intact_copy(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, _, dest = installed(tmp_path, project)
    assert life(sha, reg, "activate", "--confirm")["ok"]
    assert life(sha, reg, "deactivate")["data"]["removed"] == [str(dest)]
    assert not dest.exists()


def test_a_gate_that_turns_bad_removes_the_copy(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, directory, dest = installed(tmp_path, project)
    registry.record_review(directory, "dana", "REJECT", "second look")
    r = life(sha, reg, "gate")
    assert r["data"]["state"] in ("review", "blocked") and r["data"]["removed"] == [str(dest)]
    assert not dest.exists()


def test_a_changed_copy_is_left_and_reported(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, _, dest = installed(tmp_path, project)
    (dest / "mine.txt").write_text("edited by hand")
    assert statuses(sha, reg) == ["changed"]
    r = life(sha, reg, "quarantine", "--reason", "x")
    assert r["data"]["removed"] == [] and r["data"]["left_behind"][0]["code"] == "SKILL_INSTALL_LEFT_BEHIND"
    assert (dest / "mine.txt").read_text() == "edited by hand"
    deleted = life(sha, reg, "delete", "--confirm")
    assert deleted["ok"] and deleted["data"]["left_behind"][0]["target"] == str(dest)


def test_an_installed_skill_cannot_be_deleted(tmp_path: Path, project: Path, sink: Sink) -> None:
    """Regression (T5): deleting erased installs.jsonl and orphaned the copy."""
    sha, reg, directory, dest = installed(tmp_path, project)
    assert life(sha, reg, "delete", "--confirm")["code"] == "SKILL_STILL_INSTALLED"
    assert directory.is_dir() and dest.is_dir()


def test_a_forged_log_cannot_remove_another_folder(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, directory, dest = installed(tmp_path, project)
    victim = tmp_path / "victim"
    victim.mkdir()
    (victim / "SKILL.md").write_bytes((dest / "SKILL.md").read_bytes())
    (victim / "notes.txt").write_text("hello")
    with open(directory / harness_install.INSTALLS_FILE, "a", encoding="utf-8") as fh:
        fh.write(json.dumps({"action": "install", "target": str(victim)}) + "\n")
    r = life(sha, reg, "quarantine", "--reason", "x")
    assert victim.is_dir() and r["data"]["removed"] == [str(dest)]
    assert [x["target"] for x in r["data"]["left_behind"]] == [str(victim)]


def test_an_overwrite_marks_the_older_entry_replaced(tmp_path: Path, project: Path, sink: Sink) -> None:
    sha, reg, _, dest = installed(tmp_path, project)
    other = tmp_path / "v2"
    other.mkdir()
    (other / "SKILL.md").write_text(GOOD + "v2\n")
    sha2 = cli.run(["import", str(other), "--registry", reg, "--origin", "test", "--json"])["data"]["input_sha256"]
    d2 = Path(reg) / sha2
    registry.record_validation(d2, {"mode": "full", "rules_version": "x", "findings": []})
    registry.record_scan(d2, {"coverage": "complete", "incomplete": False, "findings": []})
    registry.record_review(d2, "dana", "APPROVE", "read it")
    assert life(sha2, reg, "gate")["data"]["state"] == "approved"
    assert inst("harness-install", sha2, reg, project, "--no-dry-run", "--confirm", "--overwrite")["ok"]
    assert statuses(sha, reg) == ["replaced"] and statuses(sha2, reg) == ["intact"]
    assert life(sha, reg, "quarantine", "--reason", "x")["data"]["removed"] == []
    assert dest.is_dir()
