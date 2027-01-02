# SPDX-License-Identifier: GPL-3.0-or-later
"""D3b tests: the review attestation (append-only, bound to the content hash, strictly validated)."""
from __future__ import annotations

import json
import stat
from pathlib import Path
from typing import Any

import pytest

from cfa4_devtools.skillqa import audit, cli, registry


class Sink:
    def record(self, *a: Any) -> None:
        pass


@pytest.fixture(autouse=True)
def sink(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(audit, "default_sink", Sink)

GOOD = "---\nname: demo\ndescription: Use when the user asks for a demo skill\nlicense: MIT\n---\n# Demo\n"


def imported(tmp: Path) -> tuple[str, str]:
    d = tmp / "demo"
    d.mkdir()
    (d / "SKILL.md").write_text(GOOD)
    reg = str(tmp / "reg")
    r = cli.run(["import", str(d), "--registry", reg, "--json"])
    return r["data"]["input_sha256"], reg


def review(sha: str, reg: str, **kw: str) -> dict[str, Any]:
    args = {"reviewer": "dana", "verdict": "APPROVE", "note": "read all files"} | kw
    return cli.run(["review", sha, "--registry", reg, "--reviewer", args["reviewer"], "--verdict", args["verdict"],
                    "--note", args["note"], "--json"])


def test_review_is_recorded_and_bound_to_hash(tmp_path: Path) -> None:
    sha, reg = imported(tmp_path)
    r = review(sha, reg)
    assert r["ok"] and r["data"]["review"]["input_sha256"] == sha
    directory = Path(reg) / sha
    assert registry.last_review(directory)["verdict"] == "APPROVE"  # type: ignore[index]
    assert registry.read_states(directory)[-1]["state"] == "reviewed"
    assert stat.S_IMODE((directory / "reviews.jsonl").stat().st_mode) == 0o600


def test_reviews_are_append_only_and_latest_wins(tmp_path: Path) -> None:
    sha, reg = imported(tmp_path)
    review(sha, reg)
    review(sha, reg, verdict="REJECT", note="found a problem")
    lines = (Path(reg) / sha / "reviews.jsonl").read_text().splitlines()
    assert len(lines) == 2
    last = registry.last_review(Path(reg) / sha)
    assert last is not None and last["verdict"] == "REJECT"


def test_review_of_other_content_is_not_reused(tmp_path: Path) -> None:
    sha, reg = imported(tmp_path)
    directory = Path(reg) / sha
    (directory / "reviews.jsonl").write_text(json.dumps({"input_sha256": "0" * 64, "verdict": "APPROVE"}) + "\n")
    assert registry.last_review(directory) is None


@pytest.mark.parametrize("kw", [{"verdict": "OK"}, {"verdict": "approve"}, {"reviewer": " "}, {"note": ""},
                                {"note": "x" * 2001}, {"reviewer": "y" * 81}])
def test_invalid_review_is_rejected(tmp_path: Path, kw: dict[str, str]) -> None:
    sha, reg = imported(tmp_path)
    r = review(sha, reg, **kw)
    assert not r["ok"] and r["code"] == "SKILLQA_REVIEW_INVALID"
    assert registry.last_review(Path(reg) / sha) is None


def test_control_characters_are_stripped(tmp_path: Path) -> None:
    sha, reg = imported(tmp_path)
    r = review(sha, reg, note="ok\x1b[31m done\x00")
    assert r["ok"] and "\x1b" not in r["data"]["review"]["note"] and "\x00" not in r["data"]["review"]["note"]


def test_unknown_id_is_an_error_envelope(tmp_path: Path) -> None:
    _, reg = imported(tmp_path)
    r = review("deadbeef", reg)
    assert not r["ok"] and r["code"] == "SKILL_UNKNOWN_ID"


def test_no_audit_log_no_review(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    sha, reg = imported(tmp_path)
    monkeypatch.undo()
    monkeypatch.delenv("CFA4_DB_CONNINFO", raising=False)
    r = review(sha, reg)
    assert not r["ok"] and r["code"] == "AUDIT_UNAVAILABLE"
    assert registry.last_review(Path(reg) / sha) is None
