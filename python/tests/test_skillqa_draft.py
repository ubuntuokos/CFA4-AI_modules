# SPDX-License-Identifier: GPL-3.0-or-later
"""Skill drafts (CFA4-SKILLS-PLAN-001 18.3): new, modified and merged skills reach the registry through import."""
from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from cfa4_devtools.skillqa import cli, draft


def run(root: Path, *args: str) -> dict[str, Any]:
    return cli.run([*args, "--registry", str(root)])


def add(tmp_path: Path, root: Path, folder: str, body: str, files: dict[str, str]) -> str:
    source = tmp_path / folder / "tool"
    source.mkdir(parents=True)
    (source / "SKILL.md").write_text(f"---\nname: tool\ndescription: does {folder}\nallowed-tools: Read\n---\n{body}\n", encoding="utf-8")
    for name, text in files.items():
        (source / name).parent.mkdir(parents=True, exist_ok=True)
        (source / name).write_text(text, encoding="utf-8")
    return str(run(root, "import", str(source))["data"]["input_sha256"])


def snapshot(folder: Path) -> dict[str, bytes]:
    return {p.relative_to(folder).as_posix(): p.read_bytes() for p in folder.rglob("*") if p.is_file()}


def manifest(root: Path, ident: str) -> dict[str, Any]:
    value: dict[str, Any] = json.loads((root / ident / "manifest.json").read_text(encoding="utf-8"))
    return value


def test_new_modify_and_merge_reach_the_registry(tmp_path: Path) -> None:
    root = tmp_path / "skills"
    body = "Run ./scripts/run.py, see scripts/. Not my/scripts/run.py"
    first = add(tmp_path, root, "one", body, {"scripts/run.py": "1"})
    second = add(tmp_path, root, "two", "Read scripts/run.py.", {"scripts/run.py": "2"})
    before = snapshot(root / first)

    new = run(root, "draft")["data"]
    assert new["kind"] == "new" and Path(new["path"]).parent.parent == draft.drafts_root(root)
    copied = run(root, "draft", "--from", first)["data"]
    assert snapshot(Path(copied["path"])) == snapshot(root / first / "source")
    merged = run(root, "draft", "--from", first, "--from", second)["data"]
    text = (Path(merged["path"]) / "SKILL.md").read_text(encoding="utf-8")
    assert "Run parts/tool/scripts/run.py, see parts/tool/scripts/. Not my/scripts/run.py" in text
    assert "Read parts/tool-2/scripts/run.py." in text
    assert (Path(merged["path"]) / "parts" / "tool-2" / "scripts" / "run.py").read_text(encoding="utf-8") == "2"

    done = run(root, "import", merged["path"])["data"]
    saved = manifest(root, done["input_sha256"])
    assert saved["derived_from"] == [first, second] and saved["origin"]["label"] == draft.ORIGIN_LABEL
    assert done["state"] == "imported" and not Path(merged["path"]).exists()
    assert snapshot(root / first) == before
    assert {row["draft"] for row in run(root, "drafts")["data"]["drafts"]} == {new["draft"], copied["draft"]}
    assert run(root, "draft", "--draft", copied["draft"])["data"]["kind"] == "modify"


def test_a_merge_over_the_limits_is_an_error_and_leaves_no_draft(tmp_path: Path) -> None:
    root = tmp_path / "skills"
    many = {f"f{i}.txt": str(i) for i in range(120)}
    first = add(tmp_path, root, "one", "x", many)
    second = add(tmp_path, root, "two", "y", many)
    answer = run(root, "draft", "--from", first, "--from", second)
    assert not answer["ok"] and answer["code"] == "SKILL_LIMIT_EXCEEDED"
    assert run(root, "drafts")["data"]["drafts"] == []


def test_a_draft_is_named_only_by_its_own_folder(tmp_path: Path) -> None:
    root = tmp_path / "skills"
    assert run(root, "draft", "--draft", "../../etc")["code"] == "SKILL_NOT_FOUND"
    assert draft.for_path(root, tmp_path / "skill") is None
