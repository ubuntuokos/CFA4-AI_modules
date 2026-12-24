"""The workforce's mirror of the cfa4-tasks queue states must list the same variants (N5)."""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def _variants(path: Path, enum: str) -> list[str]:
    source = path.read_text(encoding="utf-8")
    match = re.search(r"pub enum " + enum + r" \{(.*?)\n\}", source, re.DOTALL)
    assert match, f"enum {enum} not found in {path}"
    return re.findall(r"^\s*([A-Z][A-Za-z]*),?\s*$", match.group(1), re.MULTILINE)


def test_the_mirror_enum_lists_the_same_variants_as_cfa4_tasks_state() -> None:
    queue = _variants(ROOT / "crates" / "tasks" / "src" / "queue.rs", "State")
    mirror = _variants(ROOT / "crates" / "workforce" / "src" / "mapping.rs", "TaskQueueState")
    assert queue, "no variants found in cfa4-tasks State (the pattern is stale)"
    assert mirror == queue


def test_the_variant_reader_catches_a_difference() -> None:
    sample = Path(__file__).with_name("_enum_probe.txt")
    sample.write_text("pub enum E {\n    A,\n    B,\n}\n", encoding="utf-8")
    try:
        assert _variants(sample, "E") == ["A", "B"]
    finally:
        sample.unlink()
