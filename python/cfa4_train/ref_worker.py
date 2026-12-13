# SPDX-License-Identifier: GPL-3.0-or-later
"""Reference training worker for gate TR-F1 (CFA4-AI-MODEL-TRAINING-001 section 11).

A tiny character-level bigram model trained with SGD and momentum, written with the standard
library only. It is the CPU test model of the CI: it exercises the whole worker protocol
(handshake, progress, atomic checkpoints, pause, stop, resume) without PyTorch, a GPU, a network or
any download. It is deterministic: the same seed and step count give byte-identical weights, with or
without a pause and resume in between.

Protocol: one JSON object per line on stdin (commands) and stdout (events). stdout carries nothing
else. Checkpoint files are written as `<name>.part`; the Rust core verifies, hashes and renames them
(the worker never marks a checkpoint valid).
"""

from __future__ import annotations

import json
import math
import os
import queue
import struct
import sys
import threading
import time
from pathlib import Path
from typing import Any

PROTOCOL = 1
WORKER = "cfa4-train-ref"
VERSION = "1"
FEATURES = ["pause", "resume", "checkpoint", "stop"]

CORPUS = (
    "a film is a sequence of cuts. the editor joins the cuts and the story starts to move. "
    "every cut has a reason, a rhythm and a sound. good editing is invisible to the viewer. "
    "the timeline keeps the exact time of every frame, and nothing is lost when work stops."
)
MASK64 = (1 << 64) - 1


class Rng:
    """A 64-bit LCG: no dependency on the `random` module, so the stream never changes."""

    def __init__(self, state: int) -> None:
        self.state = state & MASK64

    def next_u32(self) -> int:
        self.state = (self.state * 6364136223846793005 + 1442695040888963407) & MASK64
        return self.state >> 32


def emit(event: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(event, separators=(",", ":")) + "\n")
    sys.stdout.flush()


def write_safetensors(path: Path, name: str, values: list[float], shape: list[int], meta: dict[str, str]) -> None:
    data = struct.pack(f"<{len(values)}d", *values)
    header: dict[str, Any] = {
        "__metadata__": meta,
        name: {"dtype": "F64", "shape": shape, "data_offsets": [0, len(data)]},
    }
    raw = json.dumps(header, separators=(",", ":")).encode()
    raw += b" " * (-len(raw) % 8)
    with open(path, "wb") as f:
        f.write(struct.pack("<Q", len(raw)))
        f.write(raw)
        f.write(data)
        f.flush()
        os.fsync(f.fileno())


def read_safetensors(path: Path, name: str) -> list[float]:
    blob = path.read_bytes()
    (hlen,) = struct.unpack("<Q", blob[:8])
    header = json.loads(blob[8 : 8 + hlen])
    begin, end = header[name]["data_offsets"]
    body = blob[8 + hlen + begin : 8 + hlen + end]
    return list(struct.unpack(f"<{len(body) // 8}d", body))


def write_json(path: Path, value: dict[str, Any]) -> None:
    with open(path, "w", encoding="utf-8") as f:
        json.dump(value, f, separators=(",", ":"))
        f.flush()
        os.fsync(f.fileno())


class Model:
    def __init__(self, seed: int, params: dict[str, Any]) -> None:
        self.chars = sorted(set(CORPUS))
        self.index = {c: i for i, c in enumerate(self.chars)}
        self.v = len(self.chars)
        self.ids = [self.index[c] for c in CORPUS]
        self.lr = float(params.get("lr", 0.5))
        self.momentum = float(params.get("momentum", 0.9))
        self.batch = int(params.get("batch", 8))
        self.weights = [0.0] * (self.v * self.v)
        self.velocity = [0.0] * (self.v * self.v)
        self.rng = Rng(seed ^ 0x9E3779B97F4A7C15)

    def step(self) -> float:
        n = len(self.ids) - 1
        grad = [0.0] * len(self.weights)
        loss = 0.0
        for _ in range(self.batch):
            i = self.rng.next_u32() % n
            prev, nxt = self.ids[i], self.ids[i + 1]
            row = self.weights[prev * self.v : (prev + 1) * self.v]
            top = max(row)
            exps = [math.exp(x - top) for x in row]
            total = sum(exps)
            loss += -(row[nxt] - top - math.log(total))
            for j in range(self.v):
                grad[prev * self.v + j] += exps[j] / total - (1.0 if j == nxt else 0.0)
        scale = 1.0 / self.batch
        for k, g in enumerate(grad):
            self.velocity[k] = self.momentum * self.velocity[k] + g * scale
            self.weights[k] -= self.lr * self.velocity[k]
        return loss * scale


def save_checkpoint(out: Path, step: int, seed: int, model: Model) -> dict[str, Any]:
    weights = f"ckpt-{step:08d}.safetensors"
    optimizer = f"ckpt-{step:08d}.optimizer.json"
    meta = {"step": str(step), "seed": str(seed), "model": "bigram-ref"}
    write_safetensors(out / (weights + ".part"), "bigram", model.weights, [model.v, model.v], meta)
    write_json(
        out / (optimizer + ".part"),
        {"step": step, "rng": model.rng.state, "velocity": model.velocity},
    )
    return {"type": "checkpoint_written", "step": step, "weights_file": weights, "optimizer_file": optimizer}


def stdin_reader(commands: queue.Queue[dict[str, Any] | None]) -> None:
    for line in sys.stdin:
        line = line.strip()
        if line:
            try:
                commands.put(json.loads(line))
            except json.JSONDecodeError:
                commands.put({"type": "_bad"})
    commands.put(None)


def fail(code: str, message: str, retryable: bool = False) -> int:
    emit({"type": "error", "code": code, "message": message, "retryable": retryable})
    return 1


def run(start: dict[str, Any], commands: queue.Queue[dict[str, Any] | None]) -> int:
    out = Path(start["out_dir"])
    seed = int(start["seed"])
    total = int(start["total_steps"])
    every = max(1, int(start["checkpoint_every"]))
    params: dict[str, Any] = start.get("params") or {}
    pace = float(params.get("sleep_ms", 0)) / 1000.0
    model = Model(seed, params)
    step = 0
    resume = start.get("resume")
    if resume:
        model.weights = read_safetensors(Path(resume["weights_path"]), "bigram")
        state = json.loads(Path(resume["optimizer_path"]).read_text(encoding="utf-8"))
        model.velocity = [float(x) for x in state["velocity"]]
        model.rng = Rng(int(state["rng"]))
        step = int(resume["step"])
    while step < total:
        cmd: dict[str, Any] | None = None
        try:
            cmd = commands.get_nowait()
            if cmd is None:  # stdin closed: the core is gone, stop without a checkpoint
                return 0
        except queue.Empty:
            pass
        if cmd is not None:
            kind = cmd.get("type")
            if kind == "pause":
                emit(save_checkpoint(out, step, seed, model))
                emit({"type": "paused", "step": step})
                return 0
            if kind in ("stop", "shutdown"):
                return 0
            if kind == "save_checkpoint":
                emit(save_checkpoint(out, step, seed, model))
        loss = model.step()
        step += 1
        emit(
            {
                "type": "progress",
                "step": step,
                "total_steps": total,
                "loss": loss,
                "lr": model.lr,
                "tokens_per_s": 0.0,
            }
        )
        if step % every == 0 and step < total:
            emit(save_checkpoint(out, step, seed, model))
        if pace:
            time.sleep(pace)
    emit(save_checkpoint(out, step, seed, model))
    emit({"type": "finished", "step": step})
    return 0


def main() -> int:
    commands: queue.Queue[dict[str, Any] | None] = queue.Queue()
    threading.Thread(target=stdin_reader, args=(commands,), daemon=True).start()
    hello = commands.get()
    if not hello or hello.get("type") != "hello" or hello.get("protocol") != PROTOCOL:
        return fail("protocol", "expected hello with protocol 1")
    emit({"type": "ready", "protocol": PROTOCOL, "worker": WORKER, "version": VERSION, "features": FEATURES})
    start = commands.get()
    if not start or start.get("type") != "start":
        return 0
    try:
        return run(start, commands)
    except Exception as e:  # the worker's failure stays in the worker process
        return fail("worker_failed", f"{type(e).__name__}: {e}")


if __name__ == "__main__":
    sys.exit(main())
