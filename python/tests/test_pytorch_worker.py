# SPDX-License-Identifier: GPL-3.0-or-later
"""AI-F6-2: the PyTorch worker skeleton (workers/pytorch/cfa4_pytorch_worker).

The protocol, validation, host and VRAM-ledger tests use a fake backend (no torch needed). The tests with a real
tiny model run only where torch and safetensors are installed (`workers/pytorch` environment); a CPU wheel is enough.
"""

from __future__ import annotations

import hashlib
import importlib
import io
import json
import struct
import sys
from pathlib import Path
from typing import Any

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "workers" / "pytorch"))

# Loaded by name: the worker package lives outside `python/` (a separate environment), so mypy does not follow it.
p: Any = importlib.import_module("cfa4_pytorch_worker.protocol")
_ledger: Any = importlib.import_module("cfa4_pytorch_worker.ledger")
_worker: Any = importlib.import_module("cfa4_pytorch_worker.worker")
VramLedger, VramRefused = _ledger.VramLedger, _ledger.VramRefused
ModelHost, parse_request, serve = _worker.ModelHost, _worker.parse_request, _worker.serve


def safetensors_bytes(tensors: dict[str, tuple[list[int], list[float]]]) -> bytes:
    """A minimal F32 safetensors file, written by hand (nothing binary is committed, R6.4)."""
    header: dict[str, Any] = {}
    body = b""
    for name, (shape, values) in tensors.items():
        raw = struct.pack(f"<{len(values)}f", *values)
        header[name] = {"dtype": "F32", "shape": shape, "data_offsets": [len(body), len(body) + len(raw)]}
        body += raw
    head = json.dumps(header, separators=(",", ":")).encode()
    head += b" " * (-len(head) % 8)
    return struct.pack("<Q", len(head)) + head + body


MODEL = safetensors_bytes({"weight": ([2, 3], [1, 0, -1, 0, 1, 1]), "bias": ([2], [0.5, -10])})
SHA = hashlib.sha256(MODEL).hexdigest()


class FakeBackend:
    def __init__(self, free: int | None = None, oom: bool = False, cuda: bool = True) -> None:
        self.free, self.oom, self.cuda = free, oom, cuda
        self.loaded = 0
        self.unloaded = 0

    def device_available(self, device: str) -> bool:
        return device == "cpu" or self.cuda

    def free_bytes(self, device: str) -> int | None:
        return None if device == "cpu" else self.free

    def load(self, blob: bytes, arch: str, device: str) -> object:
        self.loaded += 1
        return object()

    def weight_bytes(self, model: object) -> int:
        return 1000

    def run(self, model: object, shape: tuple[int, ...], data: list[float], device: str, seed: int) -> list[float]:
        if self.oom:
            raise MemoryError("boom")
        return [max(x, 0.0) for x in data]

    def unload(self, model: object, device: str) -> None:
        self.unloaded += 1

    def is_oom(self, exc: BaseException) -> bool:
        return isinstance(exc, MemoryError)


def req(path: Path, **over: Any) -> dict[str, Any]:
    base: dict[str, Any] = {
        "modelPath": str(path),
        "modelSha256": SHA,
        "licenseAccepted": True,
        "arch": "linear_relu",
        "device": "cpu",
        "shape": [1, 3],
        "data": [1.0, 2.0, 3.0],
    }
    base.update(over)
    return base


@pytest.fixture
def model_file(tmp_path: Path) -> Path:
    f = tmp_path / "m.safetensors"
    f.write_bytes(MODEL)
    return f


def kind_of(raw: Any) -> str:
    with pytest.raises(p.RunError) as e:
        parse_request(raw)
    return str(e.value.kind)


def test_a_request_is_validated_strictly(model_file: Path) -> None:
    assert parse_request(req(model_file)).shape == (1, 3)
    assert kind_of(req(model_file, licenseAccepted=False)) == p.LICENSE_MISSING
    assert kind_of({**req(model_file), "extra": 1}) == p.INVALID_REQUEST
    assert kind_of(req(model_file, modelSha256="zz")) == p.INVALID_REQUEST
    assert kind_of(req(model_file, device="gpu")) == p.INVALID_REQUEST
    assert kind_of(req(model_file, arch="pickle")) == p.INVALID_REQUEST
    assert kind_of(req(model_file, shape=[1, 4])) == p.INVALID_REQUEST  # length mismatch
    assert kind_of(req(model_file, shape=[0, 3], data=[])) == p.INVALID_REQUEST
    assert kind_of(req(model_file, shape=[1] * 9, data=[1.0])) == p.INVALID_REQUEST  # rank
    assert kind_of(req(model_file, shape=[1 << 20, 1 << 20], data=[])) == p.INVALID_REQUEST  # product bound
    assert kind_of(req(model_file, data=[1.0, float("nan"), 3.0])) == p.INVALID_REQUEST
    assert kind_of(req(model_file, data=[True, 2.0, 3.0])) == p.INVALID_REQUEST
    assert kind_of(req(model_file, vramBudgetBytes=-1)) == p.INVALID_REQUEST
    assert kind_of("nope") == p.INVALID_REQUEST


def test_the_ledger_counts_and_refuses_without_falling_back() -> None:
    led = VramLedger(lambda d: 5000 if d == "cuda:0" else None)
    led.reserve("cuda:0", 3000, None)
    led.reserve("cuda:1", 10**12, None)  # unknown free memory on another device: only the budget can refuse
    with pytest.raises(VramRefused):
        led.reserve("cuda:0", 6000, None)  # more than free
    with pytest.raises(VramRefused):
        led.reserve("cuda:0", 1000, 3500)  # passes the granted budget
    assert led.held("cuda:0") == 3000
    led.release("cuda:0", 3000)
    assert led.held("cuda:0") == 0
    led.release("cuda:0", 5)  # releasing too much never goes negative
    assert led.held("cuda:0") == 0


def test_the_host_keeps_one_model_and_unloads_on_a_new_hash(model_file: Path, tmp_path: Path) -> None:
    be = FakeBackend()
    host = ModelHost(be)
    for _ in range(2):
        out = host.run(parse_request(req(model_file)), 1)
    assert be.loaded == 1 and out["data"] == [1.0, 2.0, 3.0]
    other = safetensors_bytes({"weight": ([1, 1], [1]), "bias": ([1], [0])})
    f2 = tmp_path / "o.safetensors"
    f2.write_bytes(other)
    host.run(parse_request(req(f2, modelSha256=hashlib.sha256(other).hexdigest(), shape=[1, 1], data=[2.0])), 1)
    assert be.loaded == 2 and be.unloaded == 1
    assert host.ledger.held("cpu") == 1000
    host.unload()
    assert host.ledger.held("cpu") == 0


def test_integrity_and_device_and_vram_failures_are_named(model_file: Path, tmp_path: Path) -> None:
    host = ModelHost(FakeBackend(free=500))
    with pytest.raises(p.RunError) as e:
        host.run(parse_request(req(model_file, modelSha256="0" * 64)), 1)
    assert e.value.kind == p.MODEL_INTEGRITY
    with pytest.raises(p.RunError) as e:
        host.run(parse_request(req(tmp_path / "missing")), 1)
    assert e.value.kind == p.MODEL_INTEGRITY
    with pytest.raises(p.RunError) as e:
        host.run(parse_request(req(model_file, device="cuda:0")), 1)  # 1000 B of weights, 500 free
    assert e.value.kind == p.OUT_OF_MEMORY
    assert host.ledger.held("cuda:0") == 0
    with pytest.raises(p.RunError) as e:
        ModelHost(FakeBackend(cuda=False)).run(parse_request(req(model_file, device="cuda:0")), 1)
    assert e.value.kind == p.INVALID_REQUEST  # no silent switch to the CPU
    with pytest.raises(p.RunError) as e:
        ModelHost(FakeBackend()).run(parse_request(req(model_file, device="cuda:0", vramBudgetBytes=10)), 1)
    assert e.value.kind == p.OUT_OF_MEMORY


def test_a_backend_oom_unloads_and_the_worker_goes_on(model_file: Path) -> None:
    be = FakeBackend(oom=True)
    host = ModelHost(be)
    with pytest.raises(p.RunError) as e:
        host.run(parse_request(req(model_file)), 1)
    assert e.value.kind == p.OUT_OF_MEMORY
    assert be.unloaded == 1 and host.ledger.held("cpu") == 0


def lines(*msgs: Any) -> io.BytesIO:
    return io.BytesIO(b"".join((m if isinstance(m, bytes) else json.dumps(m).encode()) + b"\n" for m in msgs))


def test_the_serve_loop_speaks_protocol_one(model_file: Path) -> None:
    inp = lines(
        {"type": "run", "jobId": "a", "seed": 1, "params": {}, "input": req(model_file)},
        b"not json",
        {"type": "bogus"},
        {"type": "run", "jobId": "b", "seed": 1, "params": {}, "input": req(model_file, licenseAccepted=False)},
        {"type": "cancel"},
        {"type": "run", "jobId": "c", "seed": 1, "params": {}, "input": req(model_file)},
        {"type": "shutdown"},
    )
    out = io.StringIO()
    done: list[int] = []
    assert serve(inp, out, FakeBackend(), lambda: done.append(1)) == 0
    got = [json.loads(x) for x in out.getvalue().splitlines()]
    assert got[0] == {"type": "ready", "protocol": 1}
    assert [g["type"] for g in got] == ["ready", "progress", "result", "error", "error", "error", "progress", "result"]
    assert got[2]["output"]["shape"] == [1, 3] and got[2]["output"]["device"] == "cpu"
    assert [g["kind"] for g in got if g["type"] == "error"] == ["invalid_request", "invalid_request", "license_missing"]
    assert done == [1]


def test_an_oversize_line_is_refused() -> None:
    with pytest.raises(p.RunError):
        p.read_message(io.BytesIO(b"x" * (p.MAX_LINE + 5)))
    with pytest.raises(p.RunError):
        p.read_message(lines(b'{"type":"run","seed":NaN}'))


def test_a_real_tiny_model_on_the_cpu(model_file: Path) -> None:
    pytest.importorskip("torch")
    pytest.importorskip("safetensors")
    host = ModelHost(importlib.import_module("cfa4_pytorch_worker.torch_backend").TorchBackend())
    out = host.run(parse_request(req(model_file, shape=[2, 3], data=[1, 2, 3, -5, 1, 0])), 7)
    # W=[[1,0,-1],[0,1,1]], b=[0.5,-10]; relu(Wx+b)
    assert out["shape"] == [2, 2] and out["data"] == [0.0, 0.0, 0.0, 0.0]
    out = host.run(parse_request(req(model_file, shape=[1, 3], data=[4, 20, 1])), 7)
    assert out["data"] == [3.5, 11.0]
    assert host.ledger.held("cpu") == 24 + 8  # weights 2*3*4 + 2*4 bytes
    host.unload()
    bad = safetensors_bytes({"weight": ([1], [1.0]), "bias": ([1], [0.0])})
    f = model_file.with_name("bad.safetensors")
    f.write_bytes(bad)
    with pytest.raises(p.RunError) as e:
        host.run(parse_request(req(f, modelSha256=hashlib.sha256(bad).hexdigest())), 1)
    assert e.value.kind == p.WORKER_CRASH
    garbage = model_file.with_name("garbage.safetensors")
    garbage.write_bytes(b"\x80\x04 pickle-ish")
    with pytest.raises(p.RunError):
        host.run(parse_request(req(garbage, modelSha256=hashlib.sha256(garbage.read_bytes()).hexdigest())), 1)
