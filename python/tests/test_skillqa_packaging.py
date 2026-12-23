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
    assert "stage-skillqa.sh" in (ROOT / "packaging/linux/flatpak/io.github.ubuntuokos.cfa4.yml").read_text(encoding="utf-8")


def test_checkout_policy_still_resolves() -> None:
    from cfa4_devtools.skillqa import gate

    assert gate.DEFAULT_POLICY == ROOT / "config" / "dev" / "skillqa-policy.toml"
    assert os.fspath(gate.DEFAULT_POLICY).endswith("skillqa-policy.toml")
