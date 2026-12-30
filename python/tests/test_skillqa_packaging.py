"""PK-1 (SKILLEVALUATOR-001): the packaged skill-QA entry point is a closed set that works from a clean prefix."""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "packaging" / "linux" / "stage-skillqa.sh"


def _stage(tmp_path: Path) -> Path:
    prefix = tmp_path / "usr"
    done = subprocess.run(["bash", str(SCRIPT), str(ROOT), str(prefix)], capture_output=True, text=True, check=False)
    assert done.returncode == 0, done.stderr
    return prefix


def test_staged_set_is_closed(tmp_path: Path) -> None:
    prefix = _stage(tmp_path)
    py = prefix / "lib" / "cfa4" / "python"
    assert sorted(p.name for p in py.iterdir()) == ["cfa4_audit", "cfa4_devtools"]
    assert sorted(p.name for p in (py / "cfa4_devtools").iterdir()) == ["__init__.py", "skillqa"]
    assert not list(prefix.rglob("__pycache__"))
    assert (prefix / "share/cfa4/skills/policy/skillqa-policy.toml").is_file()
    assert (prefix / "share/cfa4/skills/schemas/cfa4.skillqa.report.v1.schema.json").is_file()
    assert (prefix / "share/cfa4/skills/policy/skillqa-policy.toml").read_bytes() == (ROOT / "config/dev/skillqa-policy.toml").read_bytes()


def test_staged_entry_point_runs_from_a_clean_prefix(tmp_path: Path) -> None:
    prefix = _stage(tmp_path)
    py = prefix / "lib" / "cfa4" / "python"
    env = {"PATH": "/usr/bin:/bin", "PYTHONPATH": str(py), "CFA4_SKILLS_HOME": str(tmp_path / "skills-home"), "PYTHONDONTWRITEBYTECODE": "1"}
    # -P/-s: neither the working directory nor the user site (the checkout's python/) may supply the modules
    done = subprocess.run(
        [sys.executable, "-s", "-P", "-m", "cfa4_devtools.skillqa", "list", "--json"],
        cwd=tmp_path, env=env, capture_output=True, text=True, check=False,
    )
    envelope = json.loads(done.stdout)
    assert envelope["schema"] == "cfa4.skillqa.result/1" and envelope["ok"] is True, done.stdout + done.stderr
    probe = "from cfa4_devtools.skillqa import gate; print(gate.DEFAULT_POLICY)"
    where = subprocess.run([sys.executable, "-s", "-P", "-c", probe], cwd=tmp_path, env=env, capture_output=True, text=True, check=True)
    assert Path(where.stdout.strip()) == (prefix / "share/cfa4/skills/policy/skillqa-policy.toml").resolve()


def test_every_packaging_script_stages_skillqa() -> None:
    assert "stage-skillqa.sh" in (ROOT / "packaging/linux/package.sh").read_text(encoding="utf-8")


def test_checkout_policy_still_resolves() -> None:
    from cfa4_devtools.skillqa import gate

    assert gate.DEFAULT_POLICY == ROOT / "config" / "dev" / "skillqa-policy.toml"
    assert os.fspath(gate.DEFAULT_POLICY).endswith("skillqa-policy.toml")


def _installer(prefix: Path) -> Path:
    return prefix / "lib" / "cfa4" / "skills" / "install-scanner"


def _run(script: Path, tmp_path: Path, *args: str) -> subprocess.CompletedProcess[str]:
    env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path / "home"), "CFA4_SKILLSPECTOR_HOME": str(tmp_path / "tools")}
    return subprocess.run(["bash", str(script), *args], capture_output=True, text=True, check=False, env=env)


def test_installer_and_pins_are_staged(tmp_path: Path) -> None:
    prefix = _stage(tmp_path)
    assert os.access(_installer(prefix), os.X_OK)
    scanner = prefix / "share/cfa4/skills/scanner"
    assert sorted(p.name for p in scanner.iterdir()) == [
        "skillspector-2.13.7.build.lock", "skillspector-2.13.7.lock", "skillspector-version.env",
    ]
    for lock in scanner.glob("*.lock"):
        lines = [x for x in lock.read_text(encoding="utf-8").splitlines() if x and not x.startswith("#")]
        assert any("--hash=sha256:" in x for x in lines)
        assert all("==" in x or x.lstrip().startswith("--hash=") for x in lines if not x.lstrip().startswith("#")), lock.name


def test_scanner_licence_files_are_staged_under_share_doc(tmp_path: Path) -> None:
    prefix = _stage(tmp_path)
    doc = prefix / "share/doc/cfa4/skillspector"
    assert sorted(p.name for p in doc.iterdir()) == ["LICENSE", "README.txt", "THIRD_PARTY_NOTICES.md", "dependencies.tsv"]
    assert all((doc / p.name).stat().st_size > 0 for p in doc.iterdir())


def test_installer_refuses_a_source_that_is_not_the_pinned_one(tmp_path: Path) -> None:
    prefix = _stage(tmp_path)
    junk = tmp_path / "junk.tar"
    junk.write_text("not the pinned source", encoding="utf-8")
    done = _run(_installer(prefix), tmp_path, "--source-archive", str(junk))
    assert done.returncode != 0 and "pinned SHA-256" in done.stderr, done.stderr
    assert not (tmp_path / "tools").exists(), "a refused install must not leave a venv or a directory behind"


def test_installer_offline_never_downloads(tmp_path: Path) -> None:
    prefix = _stage(tmp_path)
    (tmp_path / "wh").mkdir()
    done = _run(_installer(prefix), tmp_path, "--wheelhouse", str(tmp_path / "wh"))
    assert done.returncode != 0 and "offline mode never downloads" in done.stderr, done.stderr
    assert not (tmp_path / "tools").exists()


def test_remove_only_touches_what_the_installer_created(tmp_path: Path) -> None:
    script = _installer(_stage(tmp_path))
    foreign = tmp_path / "tools" / "skillspector" / "2.13.7"
    foreign.mkdir(parents=True)
    (foreign / "keep.txt").write_text("user data", encoding="utf-8")
    refused = _run(script, tmp_path, "--remove", "2.13.7")
    assert refused.returncode != 0 and (foreign / "keep.txt").is_file()
    (foreign / ".cfa4-managed").write_text("2.13.7 x", encoding="utf-8")
    assert _run(script, tmp_path, "--remove", "2.13.7").returncode == 0
    assert not foreign.exists() and (tmp_path / "tools" / "skillspector").is_dir()
    for bad in ("../x", "2.13", "latest", "2.13.7/../.."):
        assert _run(script, tmp_path, "--remove", bad).returncode != 0, bad


def test_real_install_remove_round_trip(tmp_path: Path) -> None:
    """Needs the network and git: set CFA4_SCANNER_E2E=1 (CI release gate, PK-4)."""
    import pytest

    if os.environ.get("CFA4_SCANNER_E2E") != "1":
        pytest.skip("set CFA4_SCANNER_E2E=1 to install the real scanner")
    script = _installer(_stage(tmp_path))
    done = _run(script, tmp_path)
    assert done.returncode == 0 and "SkillSpector v2.13.7" in done.stdout, done.stderr
    assert (tmp_path / "tools/skillspector/2.13.7/.cfa4-managed").is_file()
    assert _run(script, tmp_path).returncode == 0  # idempotent
    assert _run(script, tmp_path, "--remove", "2.13.7").returncode == 0
    assert not (tmp_path / "tools/skillspector/2.13.7").exists()


def _skillqa(prefix: Path, tmp_path: Path, *args: str) -> dict[str, object]:
    env = {
        "PATH": "/usr/bin:/bin", "HOME": str(tmp_path / "home"), "CFA4_SKILLS_HOME": str(tmp_path / "registry"),
        "PYTHONPATH": str(prefix / "lib" / "cfa4" / "python"), "PYTHONDONTWRITEBYTECODE": "1",
    }
    done = subprocess.run(
        [sys.executable, "-s", "-P", "-m", "cfa4_devtools.skillqa", *args, "--json"],
        cwd=tmp_path, env=env, capture_output=True, text=True, check=False,
    )
    return json.loads(done.stdout)  # type: ignore[no-any-return]


def test_installed_package_runs_the_skill_flow_without_the_scanner(tmp_path: Path) -> None:
    """Plan 15.8 (3): import, validate and the report run from the packaged tree; no scanner means REVIEW, not PASS."""
    prefix = _stage(tmp_path)
    inert = ROOT / "python" / "tests" / "skillqa_corpus" / "clean" / "clean-demo"
    imported = _skillqa(prefix, tmp_path, "import", str(inert))
    assert imported["ok"] is True, imported
    skill_id = imported["data"]["input_sha256"]  # type: ignore[index]
    assert _skillqa(prefix, tmp_path, "validate", skill_id, "--mode", "full")["ok"] is True
    report = _skillqa(prefix, tmp_path, "report", skill_id)
    assert report["ok"] is True and report["data"]["report"]["gate"] == "REVIEW"  # type: ignore[index]
    scan = _skillqa(prefix, tmp_path, "scan", skill_id)
    assert scan["ok"] is False and scan["code"] == "SCANNER_MISSING"
    # the exposure-changing verbs fail closed without the audit database (D-Q2), they never pass silently
    gate = _skillqa(prefix, tmp_path, "gate", skill_id)
    assert gate["ok"] is False and gate["code"] == "AUDIT_UNAVAILABLE"


def test_removing_the_scanner_keeps_the_registry(tmp_path: Path) -> None:
    """Plan 15.8 (6): the installer never touches the registry (user data)."""
    prefix = _stage(tmp_path)
    inert = ROOT / "python" / "tests" / "skillqa_corpus" / "clean" / "clean-demo"
    skill_id = _skillqa(prefix, tmp_path, "import", str(inert))["data"]["input_sha256"]  # type: ignore[index]
    managed = tmp_path / "tools" / "skillspector" / "2.13.7"
    managed.mkdir(parents=True)
    (managed / ".cfa4-managed").write_text("2.13.7 x", encoding="utf-8")
    assert _run(_installer(prefix), tmp_path, "--remove", "2.13.7").returncode == 0
    assert (tmp_path / "registry" / str(skill_id) / "manifest.json").is_file()


def test_installed_scanner_message_names_the_packaged_installer(tmp_path: Path) -> None:
    prefix = _stage(tmp_path)
    env = {"PATH": "/usr/bin:/bin", "PYTHONPATH": str(prefix / "lib" / "cfa4" / "python"), "PYTHONDONTWRITEBYTECODE": "1"}
    probe = "from cfa4_devtools.skillqa import scan; print(scan.INSTALLER)"
    where = subprocess.run([sys.executable, "-s", "-P", "-c", probe], cwd=tmp_path, env=env, capture_output=True, text=True, check=True)
    assert Path(where.stdout.strip()) == _installer(prefix).resolve()
