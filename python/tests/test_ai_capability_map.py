"""The capability namespace: SDK capability ids and their dotted aliases (N1).

``docs/ai/capability-map.toml`` is the single source: the SDK ``capability.id`` (``AU-nnn``, the row number of
``docs/ai/hang-besorolas.csv``) is canonical, dotted names are aliases. A capability name used in
``crates/ai-jobs`` must be listed here (drift guard).
"""

from __future__ import annotations

import csv
import re
import tomllib
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[2]
MAP = ROOT / "docs" / "ai" / "capability-map.toml"
CSV_FILE = ROOT / "docs" / "ai" / "hang-besorolas.csv"
TYPES_CSV = ROOT / "docs" / "ai" / "200-tipus-besorolas.csv"
ID = re.compile(r"^A[IU]-\d{3}$")
ALIAS = re.compile(r"^[a-z][a-z0-9_]*(\.[a-z0-9_]+)+$")
LITERAL = re.compile(r'capability: "([a-z0-9_.]+)"')


def _map() -> dict[str, Any]:
    return tomllib.loads(MAP.read_text(encoding="utf-8"))


def _rows() -> dict[int, str]:
    out: dict[int, str] = {}
    with CSV_FILE.open(encoding="utf-8", newline="") as handle:
        for row in csv.reader(handle):
            if row and row[0].isdigit():
                out[int(row[0])] = row[3].split()[0]
    return out


def _type_rows() -> dict[int, tuple[str, str]]:
    """Row number -> (Besorolás, family code) of the 200-type list."""
    with TYPES_CSV.open(encoding="utf-8", newline="") as handle:
        return {int(row["#"]): (row["Besorolás"], row["Motorcsalád"].split()[0]) for row in csv.DictReader(handle)}


def _all_aliases() -> list[str]:
    data = _map()
    aliases = [alias for entry in data["capability"] for alias in entry["aliases"]]
    return aliases + list(data["non_audio"]["aliases"])


def test_ids_are_unique_and_match_the_csv_row_and_family() -> None:
    rows = _rows()
    types = _type_rows()
    ids = [entry["id"] for entry in _map()["capability"]]
    assert len(ids) == len(set(ids)), "duplicate capability id"
    for entry in _map()["capability"]:
        assert ID.match(entry["id"]), f"bad id {entry['id']!r}"
        number = int(entry["id"][3:])
        if entry["id"].startswith("AU-"):
            assert number in rows, f"{entry['id']} is not a row of hang-besorolas.csv"
            assert rows[number] == entry["family"], f"{entry['id']}: family {entry['family']} != CSV {rows[number]}"
        else:
            assert number in types, f"{entry['id']} is not a row of 200-tipus-besorolas.csv"
            assert types[number] == ("Képesség", entry["family"]), f"{entry['id']}: not a Képesség row of that family"


def test_every_capability_row_of_the_200_types_is_in_the_map() -> None:
    """AC-18: the 200 types map onto the 32 capabilities; no capability row is missing from the map."""
    capabilities = sorted(number for number, (kind, _family) in _type_rows().items() if kind == "Képesség")
    assert len(capabilities) == 32
    mapped = {int(entry["id"][3:]) for entry in _map()["capability"] if entry["id"].startswith("AI-")}
    assert mapped == set(capabilities)


def test_aliases_are_well_formed_and_unique_across_the_map() -> None:
    aliases = _all_aliases()
    assert len(aliases) == len(set(aliases)), "an alias maps to two capabilities"
    for alias in aliases:
        assert ALIAS.match(alias), f"bad alias {alias!r}"


def test_every_capability_has_an_alias_and_a_note() -> None:
    for entry in _map()["capability"]:
        assert entry["aliases"], f"{entry['id']} has no alias"
        assert entry.get("note", "").strip(), f"{entry['id']} has no note"


# Test-only literals in crates/ai-jobs/src/cpu_policy.rs. They are not capability names
# and the map must not invent a canonical id for them.
CPU_POLICY_TEST_LITERALS = frozenset({"image_gen", "mystery", "translation", "translational_drift", "tts", "video_gen", "video_gen.svd"})


def _known_names() -> set[str]:
    data = _map()
    ids = {entry["id"] for entry in data["capability"]}
    return ids | set(_all_aliases())


def _unmapped(source: str) -> list[str]:
    known = _known_names() | CPU_POLICY_TEST_LITERALS
    return sorted(set(LITERAL.findall(source)) - known)


def test_camera_aliases_are_listed_as_non_audio() -> None:
    aliases = set(_map()["non_audio"]["aliases"])
    for name in ("camera.motion", "camera.lens", "camera.virtual_match", "camera.scene", "camera.production"):
        assert name in aliases, f"{name} is missing from capability-map.toml [non_audio]"


def test_every_capability_name_used_in_ai_jobs_is_mapped() -> None:
    text = "\n".join(path.read_text(encoding="utf-8") for path in (ROOT / "crates" / "ai-jobs" / "src").glob("*.rs"))
    assert LITERAL.findall(text), "the scan found no capability literal (the pattern is stale)"
    assert _unmapped(text) == []


def test_the_drift_guard_catches_an_unmapped_name() -> None:
    assert _unmapped('capability: "audio.not.mapped"') == ["audio.not.mapped"]
    assert _unmapped('capability: "audio.align.en"') == []
    assert _unmapped('capability: "AU-024"') == []


def test_cpu_policy_test_literals_are_not_capability_names() -> None:
    source = (ROOT / "crates" / "ai-jobs" / "src" / "cpu_policy.rs").read_text(encoding="utf-8")
    found = set(LITERAL.findall(source))
    for name in sorted(CPU_POLICY_TEST_LITERALS):
        assert name in found, f"{name} is no longer a cpu_policy literal; the drift guard needs a new reading"
    assert _unmapped(source) == []
    assert "audio.not.mapped" not in CPU_POLICY_TEST_LITERALS
