# SPDX-License-Identifier: GPL-3.0-or-later
"""Request validation, model host and serve loop of the PyTorch worker (AI-F6-2).

`run` input (unknown fields are refused):

    {"modelPath": "/…/model.safetensors", "modelSha256": "<64 hex>", "licenseAccepted": true,
     "arch": "linear_relu", "device": "cpu" | "cuda:N", "vramBudgetBytes": 123 (optional),
     "shape": [1, 4], "data": [1.0, 2.0, ...]}

Rules: the model file is read once, hashed, and the same bytes are loaded (safetensors only, never pickle);
`licenseAccepted` must be true (the Job Manager sets it from the stored acceptance); the device is explicit
and never switched silently (a missing CUDA device is `invalid_request`); the VRAM ledger refuses what does not
fit (`out_of_memory`); every number from the input is hostile; one model stays resident, a different hash
unloads the old one first; a crash in a run is an `error` line, not a dead worker.

A stem job (`input` with an `operation`, see `stem_request`) works on files in `params.jobDir`; a
`cancel` is honoured between its chunks and answered with `cancelled`.
"""

from __future__ import annotations

import hashlib
import math
import os
import queue
import re
import threading
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any, BinaryIO, Protocol, TextIO

from . import protocol as p
from . import stem_request
from .ledger import VramLedger, VramRefused

MAX_MODEL_BYTES = 1024 * 1024 * 1024
MAX_ELEMENTS = 16 * 1024 * 1024
MAX_RANK = 8
ARCHS = ("linear_relu",)
_HEX64 = re.compile(r"^[0-9a-fA-F]{64}$")
_DEVICE = re.compile(r"^(cpu|cuda:[0-9]{1,2})$")
_KEYS = {"modelPath", "modelSha256", "licenseAccepted", "arch", "device", "vramBudgetBytes", "shape", "data"}
_MSG_KEYS = {"type", "jobId", "seed", "params", "input"}


@dataclass(frozen=True)
class Request:
    model_path: str
    model_sha256: str
    arch: str
    device: str
    vram_budget: int | None
    shape: tuple[int, ...]
    data: list[float]


class Backend(Protocol):
    """What the host needs from torch; a fake in tests, `TorchBackend` in production."""

    def device_available(self, device: str) -> bool: ...
    def free_bytes(self, device: str) -> int | None: ...
    def load(self, blob: bytes, arch: str, device: str) -> Any: ...
    def weight_bytes(self, model: Any) -> int: ...
    def run(self, model: Any, shape: tuple[int, ...], data: list[float], device: str, seed: int) -> list[float]: ...
    def unload(self, model: Any, device: str) -> None: ...
    def is_oom(self, exc: BaseException) -> bool: ...
    def run_stems(
        self, request: stem_request.StemRequest, job_dir: str, cancel: threading.Event, progress: Callable[[int], None]
    ) -> dict[str, Any]: ...


def _int(v: Any, what: str, lo: int, hi: int) -> int:
    if isinstance(v, bool) or not isinstance(v, int) or not lo <= v <= hi:
        raise p.RunError(p.INVALID_REQUEST, f"{what} must be an integer in {lo}..{hi}")
    return v


def parse_request(raw: Any) -> Request:
    if not isinstance(raw, dict):
        raise p.RunError(p.INVALID_REQUEST, "input is not an object")
    extra = set(raw) - _KEYS
    if extra:
        raise p.RunError(p.INVALID_REQUEST, f"unknown input field: {sorted(extra)[0]}")
    missing = (_KEYS - {"vramBudgetBytes"}) - set(raw)
    if missing:
        raise p.RunError(p.INVALID_REQUEST, f"missing input field: {sorted(missing)[0]}")
    if raw["licenseAccepted"] is not True:
        raise p.RunError(p.LICENSE_MISSING, "the model's terms are not accepted")
    path, sha, arch, device = raw["modelPath"], raw["modelSha256"], raw["arch"], raw["device"]
    if not isinstance(path, str) or not path:
        raise p.RunError(p.INVALID_REQUEST, "modelPath must be a non-empty string")
    if not isinstance(sha, str) or not _HEX64.match(sha):
        raise p.RunError(p.INVALID_REQUEST, "modelSha256 must be 64 hex characters")
    if arch not in ARCHS:
        raise p.RunError(p.INVALID_REQUEST, f"unknown arch (known: {', '.join(ARCHS)})")
    if not isinstance(device, str) or not _DEVICE.match(device):
        raise p.RunError(p.INVALID_REQUEST, "device must be 'cpu' or 'cuda:N'")
    budget = raw.get("vramBudgetBytes")
    if budget is not None:
        budget = _int(budget, "vramBudgetBytes", 0, 1 << 50)
    shape_raw, data = raw["shape"], raw["data"]
    if not isinstance(shape_raw, list) or not 1 <= len(shape_raw) <= MAX_RANK:
        raise p.RunError(p.INVALID_REQUEST, f"shape must be a list of 1..{MAX_RANK} dimensions")
    shape = tuple(_int(d, "dimension", 1, MAX_ELEMENTS) for d in shape_raw)
    count = 1
    for d in shape:
        count *= d
        if count > MAX_ELEMENTS:
            raise p.RunError(p.INVALID_REQUEST, f"more than {MAX_ELEMENTS} elements")
    if not isinstance(data, list) or len(data) != count:
        raise p.RunError(p.INVALID_REQUEST, "data length does not match shape")
    for x in data:
        if isinstance(x, bool) or not isinstance(x, (int, float)) or not math.isfinite(x):
            raise p.RunError(p.INVALID_REQUEST, "data must be finite numbers")
    return Request(path, sha.lower(), arch, device, budget, shape, [float(x) for x in data])


class ModelHost:
    """One resident model, a per-device VRAM ledger, and the run path."""

    def __init__(self, backend: Backend) -> None:
        self._b = backend
        self.ledger = VramLedger(backend.free_bytes)
        self._model: Any = None
        self._key: tuple[str, str, str] | None = None
        self._reserved = 0

    def unload(self) -> None:
        if self._model is not None and self._key is not None:
            device = self._key[2]
            try:
                self._b.unload(self._model, device)
            finally:
                self.ledger.release(device, self._reserved)
                self._model, self._key, self._reserved = None, None, 0

    def _read_model(self, req: Request) -> bytes:
        try:
            with open(req.model_path, "rb") as f:
                blob = f.read(MAX_MODEL_BYTES + 1)
        except OSError as exc:
            raise p.RunError(p.MODEL_INTEGRITY, f"cannot read the model: {exc.strerror}") from exc
        if len(blob) > MAX_MODEL_BYTES:
            raise p.RunError(p.MODEL_INTEGRITY, "model file is too large")
        if hashlib.sha256(blob).hexdigest() != req.model_sha256:
            raise p.RunError(p.MODEL_INTEGRITY, "model SHA-256 does not match")
        return blob

    def run_stems(
        self, raw: Any, params: Any, cancel: threading.Event, progress: Callable[[int], None]
    ) -> dict[str, Any]:
        """A stem job: its own models, loaded for this job only."""
        request = stem_request.parse(raw)
        job_dir = params.get("jobDir") if isinstance(params, dict) else None
        if not isinstance(job_dir, str) or not os.path.isabs(job_dir) or not os.path.isdir(job_dir):
            raise p.RunError(p.INVALID_REQUEST, "params.jobDir must be an existing absolute folder")
        if request.device != "cpu" and not self._b.device_available(request.device):
            raise p.RunError(p.INVALID_REQUEST, f"{request.device} is not available (no silent fallback)")
        self.unload()
        try:
            return self._b.run_stems(request, job_dir, cancel, progress)
        except p.RunError:
            raise
        except Exception as exc:  # noqa: BLE001 - every backend failure becomes an error line
            if type(exc).__name__ == "Cancelled":
                raise
            if self._b.is_oom(exc):
                raise p.RunError(p.OUT_OF_MEMORY, "the device ran out of memory") from exc
            raise p.RunError(p.WORKER_CRASH, f"{type(exc).__name__}: {exc}") from exc

    def run(self, req: Request, seed: int) -> dict[str, Any]:
        if req.device != "cpu" and not self._b.device_available(req.device):
            raise p.RunError(p.INVALID_REQUEST, f"{req.device} is not available (no silent fallback)")
        key = (req.model_sha256, req.arch, req.device)
        try:
            if self._key != key:
                self.unload()
                blob = self._read_model(req)
                self._load(blob, req)
            activation = 8 * len(req.data)  # input + output working set, f32, generous
            self.ledger.reserve(req.device, activation, req.vram_budget)
            try:
                out = self._b.run(self._model, req.shape, req.data, req.device, seed)
            finally:
                self.ledger.release(req.device, activation)
        except VramRefused as exc:
            raise p.RunError(p.OUT_OF_MEMORY, str(exc)) from exc
        except p.RunError:
            raise
        except Exception as exc:  # noqa: BLE001 - every backend failure becomes an error line
            if self._b.is_oom(exc):
                self.unload()
                raise p.RunError(p.OUT_OF_MEMORY, "the device ran out of memory") from exc
            raise p.RunError(p.WORKER_CRASH, f"{type(exc).__name__}: {exc}") from exc
        if not all(math.isfinite(x) for x in out):
            raise p.RunError(p.WORKER_CRASH, "the model produced a non-finite value")
        return {
            "shape": list(req.shape[:-1]) + [len(out) // max(1, _rows(req.shape))],
            "data": out,
            "device": req.device,
        }

    def _load(self, blob: bytes, req: Request) -> None:
        model = self._b.load(blob, req.arch, req.device)
        need = self._b.weight_bytes(model)
        try:
            self.ledger.reserve(req.device, need, req.vram_budget)
        except VramRefused:
            self._b.unload(model, req.device)
            raise
        self._model, self._key, self._reserved = model, (req.model_sha256, req.arch, req.device), need


def _rows(shape: tuple[int, ...]) -> int:
    n = 1
    for d in shape[:-1]:
        n *= d
    return n


def _reader(inp: BinaryIO, inbox: queue.Queue[tuple[Any, threading.Event]]) -> None:
    """Reads ahead so a `cancel` is seen during a run: it marks the last `run` read before it."""
    current = threading.Event()
    try:
        while True:
            try:
                msg = p.read_message(inp)
            except p.RunError as exc:
                inbox.put((exc, current))
                continue
            if msg is not None and msg["type"] == "run":
                current = threading.Event()
            elif msg is not None and msg["type"] == "cancel":
                current.set()
                continue
            inbox.put((msg, current))
            if msg is None or msg["type"] == "shutdown":
                return
    except Exception as exc:  # noqa: BLE001 - a broken pipe ends the worker, it does not crash it
        inbox.put((p.RunError(p.WORKER_CRASH, f"{type(exc).__name__}: {exc}"), current))
        inbox.put((None, current))


def serve(inp: BinaryIO, out: TextIO, backend: Backend, on_exit: Callable[[], None] | None = None) -> int:
    """The protocol loop. A `cancel` stops a stem job between chunks; short runs ignore it."""
    host = ModelHost(backend)
    inbox: queue.Queue[tuple[Any, threading.Event]] = queue.Queue(maxsize=16)
    p.send(out, p.ready())
    threading.Thread(target=_reader, args=(inp, inbox), daemon=True).start()

    def progress(permille: int) -> None:
        p.send(out, {"type": "progress", "permille": permille})

    try:
        while True:
            msg, cancel = inbox.get()
            if isinstance(msg, p.RunError):
                p.send(out, p.error(msg.kind, msg.message))
                continue
            if msg is None:
                return 0
            kind = msg["type"]
            if kind == "shutdown":
                return 0
            if kind != "run" or set(msg) - _MSG_KEYS:
                p.send(out, p.error(p.INVALID_REQUEST, "unexpected message"))
                continue
            try:
                seed = _int(msg.get("seed", 0), "seed", 0, (1 << 64) - 1)
                raw = msg.get("input")
                if isinstance(raw, dict) and "operation" in raw:
                    result = host.run_stems(raw, msg.get("params"), cancel, progress)
                else:
                    result = host.run(parse_request(raw), seed)
                progress(1000)
                p.send(out, {"type": "result", "output": result})
            except p.RunError as exc:
                p.send(out, p.error(exc.kind, exc.message))
            except Exception as exc:  # noqa: BLE001 - a bug in one run must not kill the worker
                if type(exc).__name__ == "Cancelled":
                    p.send(out, {"type": "cancelled"})
                else:
                    p.send(out, p.error(p.WORKER_CRASH, f"{type(exc).__name__}: {exc}"))
    finally:
        try:
            host.unload()
        finally:
            if on_exit is not None:
                on_exit()
