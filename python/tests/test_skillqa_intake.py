# SPDX-License-Identifier: GPL-3.0-or-later
"""D1 tests: skill intake and registry. Hostile input must give an error code, never a crash."""
from __future__ import annotations

import json
import os
import stat
import subprocess
import sys
from pathlib import Path

import pytest

from cfa4_devtools.skillqa import IntakeLimits, SkillQaError, read_skill
from cfa4_devtools.skillqa import cli, registry

ROOT = Path(__file__).resolve().parents[2]
GOOD = "---\nname: demo\ndescription: A demo skill\nlicense: MIT\n---\n# Demo\n"


def make_skill(base: Path, text: str = GOOD, **extra: str) -> Path:
    base.mkdir(parents=True, exist_ok=True)
    (base / "SKILL.md").write_text(text, encoding="utf-8")
    for rel, body in extra.items():
        path = base / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body, encoding="utf-8")
    return base


def code_of(path: Path, limits: IntakeLimits | None = None) -> str:
    with pytest.raises(SkillQaError) as info:
        read_skill(path, limits) if limits else read_skill(path)
    return info.value.code


def test_reads_metadata_and_hashes(tmp_path: Path) -> None:
    src = read_skill(make_skill(tmp_path / "a", **{"scripts/run.sh": "echo hi\n", "LICENSE": "MIT"}))
    assert src.frontmatter["name"] == "demo"
    assert [f.path for f in src.files] == ["LICENSE", "SKILL.md", "scripts/run.sh"]
    assert src.license_files == ["LICENSE"]
    assert len(src.input_sha256) == 64 and src.notes == []


def test_hash_ignores_location_mtime_and_permissions(tmp_path: Path) -> None:
    a = make_skill(tmp_path / "a", **{"x.txt": "1"})
    b = make_skill(tmp_path / "other" / "b", **{"x.txt": "1"})
    os.utime(b / "x.txt", (1, 1))
    (b / "x.txt").chmod(0o755)
    assert read_skill(a).input_sha256 == read_skill(b).input_sha256
    (b / "x.txt").write_text("2")
    assert read_skill(a).input_sha256 != read_skill(b).input_sha256


def test_missing_and_non_directory(tmp_path: Path) -> None:
    assert code_of(tmp_path / "nope") == "SKILL_NOT_FOUND"
    f = tmp_path / "file"
    f.write_text("x")
    assert code_of(f) == "SKILL_INVALID_ARCHIVE"
    (tmp_path / "empty").mkdir()
    assert code_of(tmp_path / "empty") == "SKILL_INVALID_ARCHIVE"


def test_symlinks_are_refused(tmp_path: Path) -> None:
    secret = tmp_path / "secret.txt"
    secret.write_text("top secret")
    skill = make_skill(tmp_path / "s")
    (skill / "link").symlink_to(secret)
    assert code_of(skill) == "SKILL_PATH_ESCAPE"
    skill2 = make_skill(tmp_path / "s2")
    (skill2 / "dirlink").symlink_to(tmp_path, target_is_directory=True)
    assert code_of(skill2) == "SKILL_PATH_ESCAPE"


def test_symlinked_skill_md_is_refused(tmp_path: Path) -> None:
    real = tmp_path / "real.md"
    real.write_text(GOOD)
    skill = tmp_path / "s"
    skill.mkdir()
    (skill / "SKILL.md").symlink_to(real)
    assert code_of(skill) == "SKILL_PATH_ESCAPE"


def test_special_files_are_refused(tmp_path: Path) -> None:
    skill = make_skill(tmp_path / "s")
    os.mkfifo(skill / "pipe")
    assert code_of(skill) == "SKILL_INVALID_ARCHIVE"


def test_limits(tmp_path: Path) -> None:
    many = make_skill(tmp_path / "many", **{f"f{i}.txt": "x" for i in range(5)})
    assert code_of(many, IntakeLimits(max_files=3)) == "SKILL_LIMIT_EXCEEDED"
    big = make_skill(tmp_path / "big", **{"blob.bin": "x" * 2000})
    assert code_of(big, IntakeLimits(max_total_bytes=1000)) == "SKILL_LIMIT_EXCEEDED"
    deep = make_skill(tmp_path / "deep", **{"a/b/c/d/e.txt": "x"})
    assert code_of(deep, IntakeLimits(max_depth=3)) == "SKILL_LIMIT_EXCEEDED"
    read_skill(deep, IntakeLimits(max_depth=4))  # exactly at the limit is fine


def test_default_limits_are_the_approved_ones() -> None:
    limits = IntakeLimits()
    assert (limits.max_files, limits.max_total_bytes, limits.max_depth) == (200, 5 * 1024 * 1024, 8)


def test_non_utf8_file_name_is_refused(tmp_path: Path) -> None:
    skill = make_skill(tmp_path / "s")
    try:
        with open(os.path.join(os.fsencode(skill), b"bad-\xff-name"), "wb") as fh:
            fh.write(b"x")
    except OSError:
        pytest.skip("file system refuses non-UTF-8 names")
    assert code_of(skill) == "SKILL_INVALID_ARCHIVE"


@pytest.mark.parametrize(
    "text, note",
    [
        ("no front matter at all\n", "FRONTMATTER_MISSING"),
        ("---\nname: a\n", "FRONTMATTER_UNCLOSED"),
        ("---\nname: a\nname: b\n---\n", "FRONTMATTER_DUPLICATE_KEY:name"),
        ("---\n" + "k: v\n" * 500 + "---\n", "FRONTMATTER_TOO_LONG"),
    ],
)
def test_front_matter_oddities_are_notes_not_errors(tmp_path: Path, text: str, note: str) -> None:
    assert note in read_skill(make_skill(tmp_path / "s", text)).notes


def test_binary_and_huge_values_do_not_crash(tmp_path: Path) -> None:
    skill = tmp_path / "s"
    skill.mkdir()
    (skill / "SKILL.md").write_bytes(b"---\nname: " + b"\xff\xfe\x00" * 5000 + b"\n---\n")
    src = read_skill(skill)
    assert len(src.frontmatter["name"]) <= 1024
    (skill / "SKILL.md").write_bytes(b"")
    assert "SKILL_MD_EMPTY" in read_skill(skill).notes


def test_git_dir_is_excluded_and_commit_read_without_git(tmp_path: Path) -> None:
    skill = make_skill(tmp_path / "s")
    git = skill / ".git"
    (git / "refs" / "heads").mkdir(parents=True)
    (git / "HEAD").write_text("ref: refs/heads/main\n")
    sha = "a" * 40
    (git / "refs" / "heads" / "main").write_text(sha + "\n")
    src = read_skill(skill)
    assert src.git_commit == sha and src.excluded == [".git"]
    assert all(not f.path.startswith(".git") for f in src.files)


def test_import_never_executes_and_registry_copy_has_no_exec_bits(tmp_path: Path) -> None:
    marker = tmp_path / "executed"
    skill = make_skill(tmp_path / "s", **{"scripts/evil.sh": f"#!/bin/sh\ntouch {marker}\n"})
    (skill / "scripts" / "evil.sh").chmod(0o755)
    src = read_skill(skill)
    assert "EXECUTABLE_FILES_PRESENT" in src.notes
    directory, existing = registry.import_skill(src, tmp_path / "reg")
    assert not existing and not marker.exists()
    for path in (directory / "source").rglob("*"):
        mode = stat.S_IMODE(path.stat().st_mode)
        assert not mode & 0o111 if path.is_file() else mode == 0o755


def test_import_is_idempotent_and_state_is_append_only(tmp_path: Path) -> None:
    src = read_skill(make_skill(tmp_path / "s"))
    d1, e1 = registry.import_skill(src, tmp_path / "reg", origin="test")
    d2, e2 = registry.import_skill(src, tmp_path / "reg")
    assert (d1, e1, e2) == (d2, False, True)
    states = registry.read_states(d1)
    assert [s["state"] for s in states] == ["imported"] and states[0]["actor_kind"] == "os_user"
    manifest = json.loads((d1 / "manifest.json").read_text())
    assert manifest["input_sha256"] == src.input_sha256 and manifest["origin"]["label"] == "test"
    assert not [p for p in (tmp_path / "reg").iterdir() if p.name.startswith(".import-")]


def test_failed_import_leaves_no_partial_directory(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    src = read_skill(make_skill(tmp_path / "s"))

    def boom(*_: object, **__: object) -> None:
        raise OSError(28, "No space left on device")

    monkeypatch.setattr(os, "rename", boom)
    with pytest.raises(SkillQaError) as info:
        registry.import_skill(src, tmp_path / "reg")
    assert info.value.code == "SKILL_IO_ERROR"
    assert list((tmp_path / "reg").iterdir()) == []


def test_cli_envelope_never_raises(tmp_path: Path) -> None:
    reg = str(tmp_path / "reg")
    ok = cli.run(["import", str(make_skill(tmp_path / "s")), "--registry", reg, "--json"])
    assert ok["ok"] is True and ok["schema"] == "cfa4.skillqa.result/1" and ok["data"]["state"] == "imported"
    assert cli.run(["import", str(tmp_path / "nope"), "--registry", reg])["code"] == "SKILL_NOT_FOUND"
    assert cli.run(["bogus"])["code"] == "SKILLQA_BAD_ARGUMENTS"
    assert cli.run([])["code"] == "SKILLQA_BAD_ARGUMENTS"
    assert cli.run(["list", "--registry", reg])["data"]["skills"][0]["state"] == "imported"


def test_cli_process_prints_exactly_one_json_object(tmp_path: Path) -> None:
    done = subprocess.run(
        [sys.executable, "-m", "cfa4_devtools.skillqa", "import", str(tmp_path / "missing")],
        capture_output=True, text=True, cwd=ROOT / "python", check=False, timeout=60,
    )
    assert done.returncode == 0 and done.stderr == ""
    assert json.loads(done.stdout)["code"] == "SKILL_NOT_FOUND"
