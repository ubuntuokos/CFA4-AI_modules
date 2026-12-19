# SPDX-License-Identifier: GPL-3.0-or-later
"""AI-F6-1: a közös PyTorch-környezet zárfájlja szerződés (pontos verziók, hash, egy index)."""

from __future__ import annotations

import re
import tomllib
from pathlib import Path
from typing import Any

ENV = Path(__file__).resolve().parents[2] / "workers" / "pytorch"


def _pyproject() -> dict[str, Any]:
    return tomllib.loads((ENV / "pyproject.toml").read_text(encoding="utf-8"))


def test_dependencies_are_exactly_pinned() -> None:
    deps = _pyproject()["project"]["dependencies"]
    assert deps
    for dep in deps:
        assert re.fullmatch(r"[A-Za-z0-9_.-]+==[0-9][^,;<>=!~ ]*", dep), dep


def test_torch_comes_only_from_the_cu126_index() -> None:
    data = _pyproject()
    uv = data["tool"]["uv"]
    assert uv["sources"]["torch"] == {"index": "pytorch-cu126"}
    assert [i["url"] for i in uv["index"]] == ["https://download.pytorch.org/whl/cu126"]
    assert uv["index"][0]["explicit"] is True
    assert uv["environments"] == ["sys_platform == 'linux' and platform_machine == 'x86_64'"]


def test_lock_is_hash_locked_and_contains_the_pins() -> None:
    lock = tomllib.loads((ENV / "uv.lock").read_text(encoding="utf-8"))
    packages = {p["name"]: p for p in lock["package"]}
    for dep in _pyproject()["project"]["dependencies"]:
        name, version = dep.split("==")
        assert packages[name]["version"].split("+")[0] == version
    text = (ENV / "uv.lock").read_text(encoding="utf-8")
    assert text.count("sha256:") >= len(packages)


def test_no_model_files_no_conda() -> None:
    forbidden = {".safetensors", ".ckpt", ".pt", ".pth", ".onnx", ".gguf", ".bin"}
    assert not [p for p in ENV.rglob("*") if p.suffix in forbidden]
    blob = (ENV / "pyproject.toml").read_text(encoding="utf-8").lower()
    assert "conda" not in blob
