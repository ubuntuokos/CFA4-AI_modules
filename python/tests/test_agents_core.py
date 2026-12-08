"""CFA4-DEV-RULES-SYNC-001 FINAL 1.1 (M1): the shared AGENTS.md core and its repository section."""

from __future__ import annotations

import importlib.util
import sys
from pathlib import Path
from types import ModuleType

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "ci" / "agents_core.py"

CORE = "# Mag\n\n- **R0.3** [`VISION.md`](VISION.md)\n- [`docs/x.md`](docs/x.md#a)\n"


def _mod() -> ModuleType:
    spec = importlib.util.spec_from_file_location("agents_core", SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def _repo(path: Path, agents: str | None, claude: str = "@AGENTS.md\n") -> Path:
    path.mkdir(parents=True, exist_ok=True)
    if agents is not None:
        (path / "AGENTS.md").write_text(agents, encoding="utf-8")
    (path / "CLAUDE.md").write_text(claude, encoding="utf-8")
    return path


def test_repo_section_is_not_hashed() -> None:
    m = _mod()
    section = m.MARKER + "\n## Repó-specifikus kiegészítés\n- kivétel\n"
    assert m.core_hash(CORE) == m.core_hash(CORE + "\n" + section)


def test_core_change_changes_hash() -> None:
    m = _mod()
    assert m.core_hash(CORE) != m.core_hash(CORE + "- **R9.9** új\n")


def test_sync_relinks_missing_targets_and_keeps_section(tmp_path: Path) -> None:
    m = _mod()
    editor = _repo(tmp_path / "editor", CORE)
    (editor / "VISION.md").write_text("v\n", encoding="utf-8")
    section = m.MARKER + "\n## Repó-specifikus kiegészítés\n- saját sor\n"
    dest = _repo(tmp_path / "dest", "régi mag\n\n" + section, claude="# régi\n")

    assert m.cmd_sync(editor, dest) == 0
    out = (dest / "AGENTS.md").read_text(encoding="utf-8")
    assert "régi mag" not in out
    assert out.endswith(section)
    assert "](" + m.EDITOR_BLOB + "VISION.md)" in out
    assert "](" + m.EDITOR_BLOB + "docs/x.md#a)" in out
    assert (dest / "CLAUDE.md").read_text(encoding="utf-8").startswith("@AGENTS.md\n")
    assert m.cmd_check(dest) == 0


def test_check_fails_on_edited_core(tmp_path: Path) -> None:
    m = _mod()
    editor = _repo(tmp_path / "editor", CORE)
    dest = _repo(tmp_path / "dest", None)
    assert m.cmd_sync(editor, dest) == 0
    agents = dest / "AGENTS.md"
    agents.write_text(agents.read_text(encoding="utf-8") + "- csempészett sor\n", encoding="utf-8")
    assert m.cmd_check(dest) == 1


def test_check_requires_claude_import(tmp_path: Path) -> None:
    m = _mod()
    editor = _repo(tmp_path / "editor", CORE)
    dest = _repo(tmp_path / "dest", None)
    assert m.cmd_sync(editor, dest) == 0
    (dest / "CLAUDE.md").write_text("# nincs import\n", encoding="utf-8")
    assert m.cmd_check(dest) == 1


def test_sync_keeps_dot_slash_link_and_hash(tmp_path: Path) -> None:
    m = _mod()
    editor = _repo(tmp_path / "editor", CORE + "- [g](./docs/g.md)\n")
    dest = _repo(tmp_path / "dest", None)
    assert m.cmd_sync(editor, dest) == 0
    assert "](" + m.EDITOR_BLOB + "./docs/g.md)" in (dest / "AGENTS.md").read_text(encoding="utf-8")
    assert m.cmd_check(dest) == 0


def test_sync_from_synced_copy_restores_relative_links(tmp_path: Path) -> None:
    m = _mod()
    editor = _repo(tmp_path / "editor", CORE)
    middle = _repo(tmp_path / "middle", None)
    assert m.cmd_sync(editor, middle) == 0
    assert m.EDITOR_BLOB + "VISION.md" in (middle / "AGENTS.md").read_text(encoding="utf-8")
    dest = _repo(tmp_path / "dest", None)
    (dest / "VISION.md").write_text("v\n", encoding="utf-8")
    assert m.cmd_sync(middle, dest) == 0
    text = (dest / "AGENTS.md").read_text(encoding="utf-8")
    assert "](VISION.md)" in text and m.EDITOR_BLOB + "docs/x.md#a" in text
    assert m.cmd_check(dest) == 0


def test_sync_keeps_titled_links(tmp_path: Path) -> None:
    m = _mod()
    core = CORE + "- [cím](docs/y.md \"Cím\") és [`VISION.md`](VISION.md 'V')\n"
    editor = _repo(tmp_path / "editor", core)
    dest = _repo(tmp_path / "dest", None)
    (dest / "VISION.md").write_text("v\n", encoding="utf-8")
    assert m.cmd_sync(editor, dest) == 0
    text = (dest / "AGENTS.md").read_text(encoding="utf-8")
    assert "](" + m.EDITOR_BLOB + 'docs/y.md "Cím")' in text
    assert "](VISION.md 'V')" in text
    assert m.cmd_check(dest) == 0


def test_sync_refuses_unmarked_local_text(tmp_path: Path) -> None:
    m = _mod()
    editor = _repo(tmp_path / "editor", CORE)
    dest = _repo(tmp_path / "dest", "# Saját szabályok\n- helyi\n")
    assert m.cmd_sync(editor, dest) == 1
    assert (dest / "AGENTS.md").read_text(encoding="utf-8") == "# Saját szabályok\n- helyi\n"


def test_sync_overwrites_unchanged_unmarked_copy(tmp_path: Path) -> None:
    m = _mod()
    editor = _repo(tmp_path / "editor", CORE)
    dest = _repo(tmp_path / "dest", None)
    assert m.cmd_sync(editor, dest) == 0
    (editor / "AGENTS.md").write_text(CORE + "- **R9.9** új\n", encoding="utf-8")
    assert m.cmd_sync(editor, dest) == 0
    assert "R9.9" in (dest / "AGENTS.md").read_text(encoding="utf-8")
    assert m.cmd_check(dest) == 0
