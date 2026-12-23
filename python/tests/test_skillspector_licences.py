"""PK-3 (SKILLEVALUATOR-001): the shipped scanner licence inventory matches the locks and stays GPL-3-compatible."""

from __future__ import annotations

import shutil
from pathlib import Path

import pytest

from cfa4_devtools import sbom, skillspector_licences as sl

ROOT = Path(__file__).resolve().parents[2]


def test_shipped_inventory_is_consistent_with_the_locks() -> None:
    assert sl.check() == []


def test_inventory_covers_the_pins_and_skillspector() -> None:
    rows = {name: (version, lic) for name, version, lic in sl.parse(sl.DEFAULT_INVENTORY.read_text(encoding="utf-8"))}
    assert rows["skillspector"] == ("2.13.7", "Apache-2.0")
    assert len(sl.locked()) >= 80
    assert set(sl.locked()) <= set(rows)
    # the three licences PK-0 verified by hand
    assert "BSD" in rows["pyasn1-modules"][1] or rows["pyasn1-modules"][1].startswith("BSD")
    assert "BSD" in rows["python-dateutil"][1] and "BSD-3-Clause" in rows["numpy"][1]


def _copy(tmp_path: Path) -> Path:
    target = tmp_path / "dependencies.tsv"
    shutil.copy(sl.DEFAULT_INVENTORY, target)
    return target


def test_check_flags_a_forbidden_or_missing_licence_and_a_stale_version(tmp_path: Path) -> None:
    target = _copy(tmp_path)
    text = target.read_text(encoding="utf-8")
    target.write_text(text.replace("\tMIT\n", "\tAGPL-3.0-only\n", 1), encoding="utf-8")
    assert any("not allowed" in p for p in sl.check(target))
    target.write_text(text.replace("typer\t", "typer\t0.0.0-", 1), encoding="utf-8")
    assert any("typer" in p for p in sl.check(target))
    target.write_text("\n".join(line for line in text.splitlines() if not line.startswith("rich\t")) + "\n", encoding="utf-8")
    assert any("rich" in p and "not in the inventory" in p for p in sl.check(target))
    target.write_text(text.replace("\tMIT\n", "\t\n", 1), encoding="utf-8")
    assert any("has no licence" in p for p in sl.check(target))


def test_no_gpl2_only_agpl_or_proprietary_entry_ships() -> None:
    for _, _, lic in sl.parse(sl.DEFAULT_INVENTORY.read_text(encoding="utf-8")):
        assert not any(bad in lic for bad in sl.FORBIDDEN), lic


def test_sbom_lists_the_scanner_as_optional_components() -> None:
    components = sbom.scanner_components(sl.DEFAULT_INVENTORY.read_text(encoding="utf-8"))
    by_name = {c["name"]: c for c in components}
    assert len(components) == len(sl.parse(sl.DEFAULT_INVENTORY.read_text(encoding="utf-8")))
    assert all(c["scope"] == "optional" and c["purl"].startswith("pkg:pypi/") for c in components)
    assert by_name["skillspector"]["licenses"] == [{"expression": "Apache-2.0"}]
    assert by_name["tiktoken"]["licenses"] == [{"expression": "MIT"}]
    # a classifier text that is not an SPDX expression is kept as a licence name
    assert any("license" in c["licenses"][0] for c in components)
    with pytest.raises(sbom.SbomError):
        sbom.scanner_components("wrong header\n")
    with pytest.raises(sbom.SbomError):
        sbom.scanner_components("name\tversion\tlicence\nonly-two\t1\n")


def test_upstream_licence_files_are_the_pinned_ones() -> None:
    directory = ROOT / "docs" / "third-party" / "skillspector"
    assert "Apache License" in (directory / "LICENSE").read_text(encoding="utf-8")
    assert "Copyright 2026 NVIDIA CORPORATION" in (directory / "LICENSE").read_text(encoding="utf-8")
    assert "efdf5e0fd2a66f462f5697faa20886ab3727b6f800e6abe721e1ef808dde3d7d" in (directory / "README.txt").read_text(encoding="utf-8")


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("MIT", True),
        ("Apache-2.0 OR MIT", True),
        ("MPL-2.0 AND (Apache-2.0 OR MIT)", True),
        ("BSD-3-Clause AND 0BSD AND MIT AND Zlib AND CC0-1.0", True),
        ("MIT License", False),
        ("Apache Software License", False),
        ("BSD License / Apache Software License", False),
        ("Mozilla Public License 2.0 (MPL 2.0)", False),
        ("MIT OR", False),
        ("AND MIT", False),
        ("(MIT", False),
        ("MIT)", False),
        ("MIT (Apache-2.0)", False),
        ("", False),
    ],
)
def test_spdx_expression_check(text: str, expected: bool) -> None:
    assert sbom.is_spdx_expression(text) is expected


def test_spdx_expression_check_is_linear_on_hostile_input() -> None:
    import time

    hostile = "+ OR (" + ") OR (" * 20000
    start = time.perf_counter()
    assert sbom.is_spdx_expression(hostile) is False
    assert time.perf_counter() - start < 1.0
