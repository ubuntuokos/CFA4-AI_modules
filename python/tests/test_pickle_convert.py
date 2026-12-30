"""ST-6 (CFA4-MODEL-MANAGER-001 15.3/F): the pickle converter; skipped where torch is not installed."""

from __future__ import annotations

import importlib
import sys
from pathlib import Path
from typing import Any

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "workers" / "pytorch" / "cfa4_pytorch_worker"))


def test_shared_tensors_are_written_apart_and_refused_pickle_gives_nothing(tmp_path: Path) -> None:
    torch: Any = pytest.importorskip("torch")
    pytest.importorskip("safetensors")
    convert = importlib.import_module("convert")

    weights = torch.arange(6, dtype=torch.float32).reshape(2, 3)
    source, output = str(tmp_path / "m.pt"), str(tmp_path / "m.safetensors")
    torch.save({"state_dict": {"a": weights, "b": weights, "t": weights.t()}, "epoch": 1}, source)
    done = convert.convert(source, output)
    assert [t["name"] for t in done["tensors"]] == ["a", "b", "t"]
    assert done["shared"] == ["b", "t"] and done["dropped"] == ["epoch"]

    torch.save({"a": weights, "x": Path("/tmp")}, source)
    assert convert.main([source, str(tmp_path / "none.safetensors")]) == 1
    assert not (tmp_path / "none.safetensors").exists()
