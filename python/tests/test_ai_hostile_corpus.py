"""The shared hostile-input corpus stays well-formed and keeps its coverage (N11)."""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CORPUS = ROOT / "docs" / "ai" / "hostile-inputs" / "generic.json"


def _cases() -> list[dict[str, str]]:
    document = json.loads(CORPUS.read_text(encoding="utf-8"))
    assert document["schema"] == "cfa4.hostile-inputs/v1"
    cases = document["cases"]
    assert isinstance(cases, list)
    return [dict(case) for case in cases]


def test_every_case_has_a_unique_name_and_a_string_input() -> None:
    cases = _cases()
    names = [case["name"] for case in cases]
    assert len(names) == len(set(names))
    assert all(isinstance(case["input"], str) for case in cases)


def test_the_corpus_covers_the_hostile_input_classes() -> None:
    names = {case["name"] for case in _cases()}
    for required in ("empty", "truncated_object", "deep_array_nesting", "deep_object_nesting", "unknown_kind", "path_traversal_ref", "secret_shaped_value"):
        assert required in names, required
    assert len(names) >= 20
