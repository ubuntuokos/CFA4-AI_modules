# SPDX-License-Identifier: GPL-3.0-or-later
"""The skill feature's texts are translated (SKILLEVALUATOR-001 plan, ch. 14.5): `skill.*` command labels and error codes."""
from __future__ import annotations

import re
from pathlib import Path

import pytest

from cfa4_devtools.skillqa import errors
from cfa4_qt.i18n import parse_catalog

ROOT = Path(__file__).resolve().parents[2]
REQUIRED = ("hu", "es")


def _catalog(code: str) -> tuple[dict[str, str], dict[tuple[str, str], str]]:
    return parse_catalog((ROOT / "i18n" / f"{code}.tsv").read_text(encoding="utf-8"))


def _command_labels() -> list[str]:
    source = (ROOT / "crates" / "engine" / "src" / "skills.rs").read_text(encoding="utf-8")
    return re.findall(r'query\("skill\.[a-z_.]+",\s*"([^"]+)"', source)


def _error_codes() -> list[str]:
    return sorted(v for k, v in vars(errors).items() if k.isupper() and isinstance(v, str) and v == k)


def test_the_skill_commands_are_found() -> None:
    assert len(_command_labels()) >= 10


@pytest.mark.parametrize("code", REQUIRED)
def test_every_skill_command_label_is_translated(code: str) -> None:
    plain, _ = _catalog(code)
    assert [label for label in _command_labels() if label not in plain] == []


@pytest.mark.parametrize("code", REQUIRED)
def test_every_skill_error_code_has_a_translated_text(code: str) -> None:
    _, contextual = _catalog(code)
    assert [c for c in _error_codes() if ("skills.error", c) not in contextual] == []


@pytest.mark.parametrize("code", REQUIRED)
def test_the_install_texts_are_translated_with_the_same_placeholders(code: str) -> None:
    """P4b (plan 14.7): the `skills.install` frames (English source text as key) exist in hu and es and keep their {placeholders}."""
    from cfa4_devtools.skillqa.harness_install import INSTALL_TEXTS

    _, contextual = _catalog(code)
    holders = re.compile(r"\{\w+\}")
    for key, english in INSTALL_TEXTS.items():
        translated = contextual.get(("skills.install", english))
        assert translated, key
        assert sorted(holders.findall(translated)) == sorted(holders.findall(english)), key


def _panel_literals() -> list[str]:
    """Every text the Skill Manager window marks for translation: ``tr("…")`` and ``N_("…")``."""
    import ast

    found: set[str] = set()
    panels = ROOT / "python" / "cfa4_qt" / "panels"
    nodes = [n for name in ("skills.py", "skill_draft.py") for n in ast.walk(ast.parse((panels / name).read_text(encoding="utf-8")))]
    for node in nodes:
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id in ("tr", "N_") and node.args:
            arg = node.args[0]
            if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
                found.add(arg.value)
    return sorted(found)


def test_the_panel_texts_are_found() -> None:
    literals = _panel_literals()
    assert len(literals) >= 40 and "Skill Manager" in literals and "Activate…" in literals
    assert any(text.startswith("A skill is untrusted text and code.") for text in literals)


@pytest.mark.parametrize("code", REQUIRED)
def test_every_panel_text_is_translated(code: str) -> None:
    """NY-S3 / plan 14.5/1: the Skill Manager's own texts exist in hu and es (the other catalogs are held by test_qt_translations.py)."""
    plain, _ = _catalog(code)
    assert [text for text in _panel_literals() if text not in plain] == []
