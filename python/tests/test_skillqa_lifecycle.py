# SPDX-License-Identifier: GPL-3.0-or-later
"""D4b tests: the lifecycle state machine and the fail-closed audit adapter (fake sink, no database)."""
from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest

from cfa4_devtools.skillqa import SkillQaError, audit, cli, lifecycle, registry
from cfa4_devtools.skillqa.gate import GateInput, load_policy

GOOD = "---\nname: demo\ndescription: Use when the user asks for a demo skill\nlicense: MIT\n---\n# Demo\n"


class Sink:
    def __init__(self) -> None:
        self.events: list[tuple[str, str, str, dict[str, Any], str | None]] = []

    def record(self, action: str, input_sha256: str, actor_kind: str, outcome: str, change: dict[str, Any], reason_code: str | None) -> None:
        self.events.append((action, input_sha256, actor_kind, change, reason_code))


class DeadSink:
    def record(self, *a: Any, **k: Any) -> None:
        raise SkillQaError("AUDIT_UNAVAILABLE", "down")


@pytest.fixture
def sink(monkeypatch: pytest.MonkeyPatch) -> Sink:
    s = Sink()
    monkeypatch.setattr(audit, "default_sink", lambda: s)
    return s


def make(tmp: Path) -> tuple[str, str, Path]:
    d = tmp / "demo"
    d.mkdir()
    (d / "SKILL.md").write_text(GOOD)
    reg = str(tmp / "reg")
    sha = cli.run(["import", str(d), "--registry", reg, "--origin", "test", "--json"])["data"]["input_sha256"]
    return sha, reg, Path(reg) / sha


def evidence(directory: Path, findings: list[dict[str, Any]] | None = None, verdict: str = "APPROVE") -> None:
    registry.record_validation(directory, {"mode": "full", "rules_version": "x", "findings": findings or []})
    registry.record_scan(directory, {"coverage": "complete", "incomplete": False, "findings": []})
    registry.record_review(directory, "dana", verdict, "read it")


def run(verb: str, sha: str, reg: str, *extra: str) -> dict[str, Any]:
    return cli.run([verb, sha, "--registry", reg, *extra, "--json"])


def test_gate_without_evidence_is_review_never_approved(tmp_path: Path, sink: Sink) -> None:
    sha, reg, _ = make(tmp_path)
    r = run("gate", sha, reg)
    assert r["ok"] and r["data"]["gate"] == "REVIEW" and r["data"]["state"] == "review"
    assert run("activate", sha, reg, "--confirm")["code"] == "SKILL_BAD_TRANSITION"


def test_full_path_gate_activate_deactivate(tmp_path: Path, sink: Sink) -> None:
    sha, reg, directory = make(tmp_path)
    evidence(directory)
    assert run("gate", sha, reg)["data"]["state"] == "approved"
    assert run("activate", sha, reg)["code"] == "SKILL_CONFIRM_REQUIRED"
    assert run("activate", sha, reg, "--confirm")["data"]["state"] == "active"
    assert lifecycle.current_state(directory) == "active"
    assert run("deactivate", sha, reg)["data"]["state"] == "disabled"
    assert [e[0] for e in sink.events] == ["skill.gated", "skill.activated", "skill.deactivated"]


def test_informational_entries_do_not_move_exposure_state(tmp_path: Path, sink: Sink) -> None:
    sha, reg, directory = make(tmp_path)
    evidence(directory)
    run("gate", sha, reg)
    run("activate", sha, reg, "--confirm")
    registry.record_review(directory, "dana", "APPROVE", "again")
    registry.record_validation(directory, {"mode": "revalidate", "rules_version": "x", "findings": []})
    assert lifecycle.current_state(directory) == "active"


def test_critical_finding_blocks_and_activation_is_refused_even_with_reason(tmp_path: Path, sink: Sink) -> None:
    sha, reg, directory = make(tmp_path)
    evidence(directory, [{"id": "SCAN_X", "severity": "CRITICAL"}])
    assert run("gate", sha, reg)["data"]["state"] == "blocked"
    r = run("activate", sha, reg, "--confirm", "--override-reason", "I know")
    assert r["code"] == "SKILL_BLOCKED" and lifecycle.current_state(directory) == "blocked"


def test_blocked_override_disabled_by_default_policy(tmp_path: Path, sink: Sink) -> None:
    sha, reg, directory = make(tmp_path)
    evidence(directory, verdict="REJECT")
    assert run("gate", sha, reg)["data"]["state"] == "blocked"
    assert run("activate", sha, reg, "--confirm", "--override-reason", "x")["code"] == "SKILL_BLOCKED"


def test_override_needs_policy_reason_and_leaves_audit_row(tmp_path: Path, sink: Sink) -> None:
    sha, reg, directory = make(tmp_path)
    evidence(directory, verdict="REJECT")
    run("gate", sha, reg)
    policy = tmp_path / "p.toml"
    policy.write_text(Path("config/dev/skillqa-policy.toml").read_text().replace("allow_block = false", "allow_block = true"))
    assert run("activate", sha, reg, "--confirm", "--policy", str(policy))["code"] == "SKILL_CONFIRM_REQUIRED"
    r = run("activate", sha, reg, "--confirm", "--policy", str(policy), "--override-reason", "reviewed by owner")
    assert r["ok"] and sink.events[-1][4] == "OVERRIDE" and sink.events[-1][3]["override_reason"] == "reviewed by owner"


def test_quarantine_release_forces_new_gate(tmp_path: Path, sink: Sink) -> None:
    sha, reg, directory = make(tmp_path)
    evidence(directory)
    run("gate", sha, reg)
    assert run("quarantine", sha, reg)["code"] == "SKILL_CONFIRM_REQUIRED"
    assert run("quarantine", sha, reg, "--reason", "suspicious")["data"]["state"] == "quarantined"
    assert run("gate", sha, reg)["code"] == "SKILL_BAD_TRANSITION"
    assert run("release", sha, reg)["data"]["requires"] == "gate"
    assert run("activate", sha, reg, "--confirm")["code"] == "SKILL_BAD_TRANSITION"
    assert run("gate", sha, reg)["data"]["state"] == "approved"


def test_dead_audit_changes_nothing(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    sha, reg, directory = make(tmp_path)
    evidence(directory)
    monkeypatch.setattr(audit, "default_sink", lambda: DeadSink())
    before = registry.read_states(directory)
    for verb in ("gate", "quarantine"):
        r = run(verb, sha, reg, "--reason", "x")
        assert r["code"] == "AUDIT_UNAVAILABLE"
    assert registry.read_states(directory) == before


def test_no_database_configured_is_audit_unavailable(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    sha, reg, _ = make(tmp_path)
    monkeypatch.delenv("CFA4_DB_CONNINFO", raising=False)
    assert run("gate", sha, reg)["code"] == "AUDIT_UNAVAILABLE"
    assert cli.run(["list", "--registry", reg, "--json"])["ok"]  # reader verbs need no database


def test_postgres_sink_without_driver_or_db_fails_closed() -> None:
    with pytest.raises(SkillQaError) as exc:
        audit.PostgresSink("host=127.0.0.1 port=1 connect_timeout=1").record("skill.gated", "a" * 64, "os_user", "success", {}, None)
    assert exc.value.code == "AUDIT_UNAVAILABLE"


def test_gather_marks_incomplete_scan_missing(tmp_path: Path) -> None:
    _, _, directory = make(tmp_path)
    registry.record_scan(directory, {"coverage": "partial", "incomplete": True, "findings": []})
    data: GateInput = lifecycle.gather(directory)
    assert data.checks["scan"] == "missing" and data.origin_known
    assert load_policy().version >= 1


def test_scan_record_flag_appends(tmp_path: Path) -> None:
    _, _, directory = make(tmp_path)
    assert registry.last_scan(directory) is None
    registry.record_scan(directory, {"coverage": "complete", "incomplete": False, "findings": []})
    assert registry.last_scan(directory) is not None


def test_delete_needs_confirm_and_leaves_no_content_only_a_tombstone(tmp_path: Path, sink: Sink) -> None:
    sha, reg, directory = make(tmp_path)
    r = run("delete", sha, reg)
    assert r["code"] == "SKILL_CONFIRM_REQUIRED" and directory.is_dir() and sink.events == []
    r = run("delete", sha, reg, "--confirm", "--reason", "owner request")
    assert r["ok"] and r["data"]["state"] == "deleted" and r["data"]["previous_state"] == "imported"
    assert not directory.exists()
    # the audit row carries the hash and the event, never the content
    action, subject, _, change, _ = sink.events[-1]
    assert (action, subject) == ("skill.deleted", sha) and change["to"] == "deleted"
    tomb = (Path(reg) / ".deleted" / "tombstones.jsonl").read_text(encoding="utf-8")
    assert sha in tomb and "demo" not in tomb and GOOD[:20] not in tomb
    assert cli.run(["list", "--registry", reg, "--json"])["data"]["skills"] == []
    assert run("report", sha, reg)["code"] == "SKILL_UNKNOWN_ID"


def test_an_active_skill_cannot_be_deleted_until_it_is_deactivated(tmp_path: Path, sink: Sink) -> None:
    sha, reg, directory = make(tmp_path)
    evidence(directory)
    run("gate", sha, reg)
    assert run("activate", sha, reg, "--confirm")["ok"]
    assert run("delete", sha, reg, "--confirm")["code"] == "SKILL_BAD_TRANSITION" and directory.is_dir()
    assert run("deactivate", sha, reg)["ok"]
    assert run("delete", sha, reg, "--confirm")["ok"] and not directory.exists()


def test_dead_audit_deletes_nothing(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    sha, reg, directory = make(tmp_path)
    monkeypatch.setattr(audit, "default_sink", lambda: DeadSink())
    assert run("delete", sha, reg, "--confirm")["code"] == "AUDIT_UNAVAILABLE"
    assert directory.is_dir() and not (Path(reg) / ".deleted").exists()


def test_a_symlinked_registry_entry_is_never_followed(tmp_path: Path, sink: Sink) -> None:
    sha, reg, directory = make(tmp_path)
    outside = tmp_path / "outside"
    outside.mkdir()
    (outside / "keep.txt").write_text("x")
    moved = directory.rename(tmp_path / "real")
    directory.symlink_to(moved)
    r = run("delete", sha, reg, "--confirm")
    assert r["ok"] is False and (outside / "keep.txt").is_file() and moved.is_dir()


def checked(directory: Path, findings: list[dict[str, Any]] | None = None) -> None:
    registry.record_validation(directory, {"mode": "full", "rules_version": "x", "findings": findings or []})
    registry.record_scan(directory, {"coverage": "complete", "incomplete": False, "findings": []})


def approve(sha: str, reg: str, *extra: str) -> dict[str, Any]:
    return cli.run(["review", sha, "--registry", reg, "--verdict", "APPROVE", "--note", "read it", *extra, "--json"])


HIGH = {"id": "NET_ACCESS", "severity": "HIGH"}


def test_a_panel_import_without_origin_can_reach_active(tmp_path: Path, sink: Sink) -> None:
    """F3/F4: with every check done and an approval it stayed in review for ever; the acknowledgement ends that."""
    d = tmp_path / "demo"
    d.mkdir()
    (d / "SKILL.md").write_text(GOOD)
    reg = str(tmp_path / "reg")
    sha = cli.run(["import", str(d), "--registry", reg, "--json"])["data"]["input_sha256"]
    checked(Path(reg) / sha, [HIGH])
    assert approve(sha, reg)["ok"]
    r = run("gate", sha, reg)
    assert r["data"]["gate"] == "REVIEW" and set(r["data"]["reasons"]) == {"ORIGIN_UNKNOWN", "HIGH_FINDING:NET_ACCESS"}
    assert approve(sha, reg, "--acknowledge", "ORIGIN_UNKNOWN", "--acknowledge", "HIGH_FINDING:NET_ACCESS")["ok"]
    r = run("gate", sha, reg)
    assert r["data"]["gate"] == "WARN" and "ACKNOWLEDGED:ORIGIN_UNKNOWN" in r["data"]["reasons"]
    assert run("activate", sha, reg, "--confirm")["data"]["state"] == "active"
    assert [e[0] for e in sink.events].count("skill.reviewed") == 2


@pytest.mark.parametrize(
    ("finding", "extra"),
    [
        ({"id": "DATA_EXFIL", "severity": "HIGH"}, ["--acknowledge", "HIGH_FINDING:DATA_EXFIL"]),
        ({"id": "X", "severity": "CRITICAL"}, ["--acknowledge", "HIGH_FINDING:X"]),
        (HIGH, ["--acknowledge", "HIGH_FINDING:NET_ACCESS", "--actor", "agent"]),
    ],
)
def test_blockers_and_agents_cannot_acknowledge(tmp_path: Path, sink: Sink, finding: dict[str, Any], extra: list[str]) -> None:
    sha, reg, directory = make(tmp_path)
    checked(directory, [finding])
    r = approve(sha, reg, *extra)
    assert not r["ok"] and r["code"] == "SKILLQA_REVIEW_INVALID"
    assert registry.last_review(directory) is None and not sink.events


def test_an_agents_forged_acknowledgement_is_ignored_by_the_gate(tmp_path: Path, sink: Sink) -> None:
    sha, reg, directory = make(tmp_path)
    checked(directory, [HIGH])
    registry.record_review(directory, "bot", "APPROVE", "ok", actor_kind="agent", acknowledged=["HIGH_FINDING:NET_ACCESS"])
    assert run("gate", sha, reg)["data"]["gate"] == "REVIEW"


def test_the_files_verb_shows_text_and_marks_binary(tmp_path: Path, sink: Sink) -> None:
    d = tmp_path / "demo"
    d.mkdir()
    (d / "SKILL.md").write_text(GOOD)
    (d / "blob.bin").write_bytes(b"\xff\xfe\x00")
    reg = str(tmp_path / "reg")
    sha = cli.run(["import", str(d), "--registry", reg, "--json"])["data"]["input_sha256"]
    r = cli.run(["files", sha, "--registry", reg, "--json"])
    assert r["ok"] and {f["path"]: f["text"] for f in r["data"]["files"]} == {"SKILL.md": GOOD, "blob.bin": None}
    assert r["data"]["report"]["acknowledgeable"] == ["ORIGIN_UNKNOWN"] and not sink.events
