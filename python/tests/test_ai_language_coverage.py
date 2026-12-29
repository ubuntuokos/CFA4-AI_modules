"""Every CFA4-supported language has an entry for every language-dependent AI module.

The data file is the machine copy of https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-AI-NYELVI-LEFEDETTSEG-TERV-2026-12-12.md (section 3).
The language list is CFA4-editor's ``python/cfa4_qt/i18n.py`` ``LANGUAGES`` (2026-12-12); when the editor adds a
language, add it here and in the data file (the test then fails until every module has an entry).
"""

from __future__ import annotations

import tomllib
from pathlib import Path

DATA = Path(__file__).resolve().parents[2] / "docs" / "ai" / "nyelvi-lefedettseg.toml"

SUPPORTED = (
    "en en-gb en-au hu de es fr it pt-br id ja ko zh-cn ru uk pl tr nl cs vi zh-hant el sv sr-latn bg ka da fi lt hr "
    "kk sl et sr te"
).split()
MODULES = ("asr", "word_timing", "forced_align", "translation", "tts_voice", "tts_text")
STATES = {"full", "unmeasured", "partial", "planned", "none"}
NEEDS_NOTE = {"partial", "planned", "none"}


def _languages() -> dict[str, dict[str, str]]:
    data = tomllib.loads(DATA.read_text(encoding="utf-8"))
    return {entry["code"]: entry for entry in data["language"]}


def test_every_supported_language_is_listed_exactly_once() -> None:
    data = tomllib.loads(DATA.read_text(encoding="utf-8"))
    codes = [entry["code"] for entry in data["language"]]
    assert len(codes) == len(set(codes)), "duplicate language block"
    assert sorted(codes) == sorted(SUPPORTED)


def test_every_module_has_a_valid_state_for_every_language() -> None:
    for code, entry in _languages().items():
        for module in MODULES:
            state = entry.get(module)
            assert state in STATES, f"{code}.{module}: missing or unknown state {state!r}"


def test_missing_coverage_is_explained() -> None:
    for code, entry in _languages().items():
        for module in MODULES:
            if entry[module] in NEEDS_NOTE:
                assert entry.get(f"{module}_note", "").strip(), f"{code}.{module} is {entry[module]} without a note"


def test_known_hard_gap_is_recorded() -> None:
    # Croatian has no TTS voice (NY-0 report, 2026-12-12); this must not silently turn into "full".
    assert _languages()["hr"]["tts_voice"] == "none"


def test_router_language_list_matches_the_supported_languages() -> None:
    # crates/workforce/src/language.rs (the router's language filter, N8) must list the same 35 codes.
    source = (Path(__file__).resolve().parents[2] / "crates" / "workforce" / "src" / "language.rs").read_text(encoding="utf-8")
    block = source.split("SUPPORTED_LANGUAGES: [&str; ", 1)[1].split("];", 1)[0]
    codes = [item.strip().strip('"') for item in block.split("=", 1)[1].replace("[", "").split(",") if item.strip()]
    assert sorted(codes) == sorted(SUPPORTED)
