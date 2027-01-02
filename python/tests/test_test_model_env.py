"""`scripts/dev/test-model-env.sh` keeps every model under one folder (AC-67)."""

from __future__ import annotations

import subprocess
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "dev" / "test-model-env.sh"
OWNER_ROOT = "/opt/AI-modells/CFA4"
VARIABLES = (
    "CFA4_MODELS_ROOT",
    "CFA4_MODELS_DIR",
    "HF_HOME",
    "HF_HUB_CACHE",
    "TORCH_HOME",
    "XDG_CACHE_HOME",
    "OLLAMA_MODELS",
    "LIGHTCRAFT_FACE_MODELS",
)


def _source(tmp_path: Path, root: Path) -> subprocess.CompletedProcess[str]:
    """Source the script with `root` in place of the owner's folder and print the environment."""
    text = SCRIPT.read_text(encoding="utf-8")
    assert f"_cfa4_models={OWNER_ROOT}\n" in text
    copy = tmp_path / "env.sh"
    copy.write_text(text.replace(OWNER_ROOT, str(root)), encoding="utf-8")
    return subprocess.run(
        ["sh", "-c", '. "$1" || exit 1; env', "sh", str(copy)],
        capture_output=True,
        text=True,
        env={"PATH": "/usr/bin:/bin"},
        check=False,
    )


def test_every_model_variable_points_under_the_folder(tmp_path: Path) -> None:
    root = tmp_path / "models"
    root.mkdir()
    done = _source(tmp_path, root)
    assert done.returncode == 0, done.stderr
    env = dict(line.split("=", 1) for line in done.stdout.splitlines() if "=" in line)
    for name in VARIABLES:
        assert Path(env[name]).is_relative_to(root), name


def test_a_missing_folder_stops_the_run(tmp_path: Path) -> None:
    done = _source(tmp_path, tmp_path / "missing")
    assert done.returncode != 0
    assert "missing or not writable" in done.stderr
    assert not (tmp_path / "missing").exists()
