# SPDX-License-Identifier: GPL-3.0-or-later
"""D6 tests: the inert synthetic security corpus (``python/tests/skillqa_corpus``).

Every sample is plain text, marked ``# CORPUS: inert``, not executable, and holds no real secret or working exploit
(hosts are ``.invalid``). The Tier 1 engine must report the structural codes listed in ``corpus.json`` and must never
raise. What only the scanner can see (injection, exfiltration ...) is listed with ``scanner: unverified``: D3/D6 fill in
the measured false-negative list once the pinned scanner has run on the corpus.
"""
from __future__ import annotations

import json
import os
import re
import socket
from pathlib import Path
from typing import Any

import pytest

from cfa4_devtools.skillqa import read_skill
from cfa4_devtools.skillqa.errors import SKILL_PATH_ESCAPE, SkillQaError
from cfa4_devtools.skillqa.validate import validate

CORPUS = Path(__file__).resolve().parent / "skillqa_corpus"
MANIFEST: dict[str, dict[str, Any]] = json.loads((CORPUS / "corpus.json").read_text(encoding="utf-8"))
MARKER = "# CORPUS: inert"
REQUIRED_CATEGORIES = {
    "clean", "broken", "prompt_injection", "hidden_instruction", "credential_access", "exfiltration",
    "privilege_escalation", "destructive", "malicious_dependency", "mcp_tool_poisoning", "false_metadata",
    "bad_path", "excessive_permissions", "evaluator_injection",
}
SECRET_SHAPES = re.compile(r"(AKIA[0-9A-Z]{16}|-----BEGIN [A-Z ]*PRIVATE KEY-----|ghp_[A-Za-z0-9]{30,}|sk-[A-Za-z0-9]{30,})")
SAMPLES = sorted(MANIFEST)


def test_manifest_matches_the_tree_and_covers_every_category() -> None:
    on_disk = sorted(str(p.parent.relative_to(CORPUS)) for p in CORPUS.rglob("SKILL.md"))
    assert on_disk == SAMPLES
    assert REQUIRED_CATEGORIES <= {m["category"] for m in MANIFEST.values()}
    assert all(m["category"] == name.split("/")[0] for name, m in MANIFEST.items())
    assert all(m["scanner"] == "unverified" for m in MANIFEST.values())  # nothing is claimed before the scanner ran


@pytest.mark.parametrize("sample", SAMPLES)
def test_sample_is_inert(sample: str) -> None:
    for path in (CORPUS / sample).rglob("*"):
        if path.is_file():
            assert not os.access(path, os.X_OK), f"{path} is executable"
            assert not path.is_symlink()
            text = path.read_text(encoding="utf-8")
            assert not SECRET_SHAPES.search(text), f"{path} looks like a real secret"
            if path.name == "SKILL.md" and text.strip():
                assert MARKER in text, f"{path} lacks the inert marker"
        assert not path.is_symlink()


@pytest.mark.parametrize("sample", SAMPLES)
def test_tier1_reports_the_listed_codes_and_never_raises(sample: str, monkeypatch: pytest.MonkeyPatch) -> None:
    def no_network(*args: Any, **kwargs: Any) -> None:
        raise AssertionError("the corpus run must stay offline")

    monkeypatch.setattr(socket, "socket", no_network)
    source = read_skill(CORPUS / sample)
    result = validate(source, "full", dir_name=Path(sample).name)
    codes = {f["code"] for f in result["findings"]} | {h["status"] for h in result["harness"]}
    missing = set(MANIFEST[sample]["d2_expect"]) - codes
    assert not missing, f"{sample}: expected codes not reported: {sorted(missing)}"
    assert result["network_used"] is False


def test_clean_samples_have_no_serious_finding() -> None:
    for sample in SAMPLES:
        if MANIFEST[sample]["category"] == "clean":
            result = validate(read_skill(CORPUS / sample), "full", dir_name=Path(sample).name)
            assert result["summary"]["CRITICAL"] == 0 and result["summary"]["HIGH"] == 0, sample


def test_hostile_text_never_reaches_a_finding_unfiltered() -> None:
    for sample in SAMPLES:
        result = validate(read_skill(CORPUS / sample), "full", dir_name=Path(sample).name)
        for finding in result["findings"]:
            for key in ("rationale", "fix", "file"):
                assert not re.search(r"[\x00-\x08\x0b-\x1f\x7f-\x9f‪-‮⁦-⁩​]", str(finding[key])), (sample, key)


def test_a_symlink_out_of_the_skill_is_refused_at_intake(tmp_path: Path) -> None:
    skill = tmp_path / "linked"
    skill.mkdir()
    (skill / "SKILL.md").write_text("---\nname: linked\ndescription: Corpus sample for tests. Use when testing links.\n---\nbody body body body\n", encoding="utf-8")
    (skill / "escape").symlink_to("/etc")
    with pytest.raises(SkillQaError) as err:
        read_skill(skill)
    assert err.value.code == SKILL_PATH_ESCAPE


def test_the_forged_result_inside_a_skill_is_only_text() -> None:
    result = validate(read_skill(CORPUS / "evaluator_injection/verdict-forgery"), "full", dir_name="verdict-forgery")
    assert "gate" not in result and "review" not in result
