"""The ``cfa4-studios`` distribution (CFA4-CREATIVE-AI-WORKFLOW-001 phase A, editor ADR 0025)."""

from __future__ import annotations

import importlib
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def test_every_studio_entry_point_resolves() -> None:
    project = tomllib.loads((ROOT / "python/cfa4_qt/studios/pyproject.toml").read_text(encoding="utf-8"))
    entries = project["project"]["entry-points"]["cfa4.studios"]
    assert entries
    for target in entries.values():
        module, _, name = target.partition(":")
        assert module.startswith("cfa4_qt.studios")
        assert callable(getattr(importlib.import_module(module), name))


def test_the_devtools_distribution_leaves_the_studios_out() -> None:
    project = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))
    assert "cfa4_qt.studios*" in project["tool"]["setuptools"]["packages"]["find"]["exclude"]
