# SPDX-License-Identifier: GPL-3.0-or-later
"""Stem separation on files in the job folder (audio master plan 18, S2).

The network is the vendored Stem Fission; the song loop is ours, after the donor's `pipeline.py`
(MIT, commit 5f4ab8b5): same chunks, windows, edge reflection and residual, but resampled and
accumulated in blocks on disk, so memory does not grow with the length, and with a cancel check and
progress between chunks. Audio is read and written only inside the job folder; a result appears
there only when it is complete.
"""

from __future__ import annotations

import ctypes
import hashlib
import math
import os
import tempfile
import threading
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from typing import Any

import torch
import torchaudio

from . import protocol as p
from .stem_request import MODEL_SAMPLE_RATE, MODELS, QUALITY, ModelFile, StemRequest

MAX_MODEL_BYTES = 4 * 1024 * 1024 * 1024
CHUNK_SECONDS = 8
BLOCK = 1 << 19  # samples per file block
_FILTER = {"lowpass_filter_width": 64, "rolloff": 0.95, "resampling_method": "sinc_interp_kaiser", "beta": 14.77}


class Cancelled(Exception):
    """The supervisor asked to stop; nothing of the job is kept."""


@dataclass(frozen=True)
class Architecture:
    """Encoder and separator configuration of one model (donor `models.py`)."""

    encoder: dict[str, Any]
    separator: dict[str, Any]


_LARGE = {"dim": 512, "heads": 8, "bands": 256, "spectral_dim": 192, "spectral_heads": 8, "feature_layers": 33}
ARCHITECTURES = {
    "stem-fission-v1-large": Architecture({"dim": 1280, "depth": 32}, {"stems": 1, **_LARGE, "refinement_passes": 3}),
    "stem-fission-v1-small": Architecture(
        {"dim": 1024, "depth": 24},
        {
            "stems": 4,
            "dim": 384,
            "heads": 6,
            "bands": 128,
            "spectral_dim": 128,
            "spectral_heads": 4,
            "feature_layers": 25,
            "strides": (1, 2, 4, 8, 8, 4, 2, 1),
            "conv_kernel": 9,
            "value_gain": True,
        },
    ),
    "stem-fission-dereverb-v1-large": Architecture(
        {"dim": 1280, "depth": 32, "loudest_channel": True},
        {"stems": 1, **_LARGE, "value_gain": True, "band_bias": True},
    ),
}


def load_module(module: type[Any], config: Any, file: ModelFile, device: str, dtype: torch.dtype) -> Any:
    """Builds ``module(config)`` from a converted SafeTensors file: read once, hashed, then those bytes."""
    from safetensors.torch import load as load_safetensors  # noqa: PLC0415 - bytes in, never pickle

    try:
        with open(file.path, "rb") as f:
            if os.fstat(f.fileno()).st_size > MAX_MODEL_BYTES:
                raise p.RunError(p.MODEL_INTEGRITY, "model file is too large")
            blob = f.read(MAX_MODEL_BYTES + 1)
    except OSError as exc:
        raise p.RunError(p.MODEL_INTEGRITY, f"cannot read the model: {exc.strerror}") from exc
    if len(blob) > MAX_MODEL_BYTES or hashlib.sha256(blob).hexdigest() != file.sha256:
        raise p.RunError(p.MODEL_INTEGRITY, "model SHA-256 does not match")
    try:
        state = load_safetensors(blob)
        del blob
        with torch.device("meta"):
            model = module(config)
        model.load_state_dict({n: t.to(device, dtype) for n, t in state.items()}, assign=True)
    except torch.cuda.OutOfMemoryError:
        raise
    except Exception as exc:  # noqa: BLE001 - a wrong file must not take the worker down
        raise p.RunError(p.MODEL_INTEGRITY, f"the file is not this model: {type(exc).__name__}") from exc
    return model.eval().requires_grad_(False)


def resample_blocks(
    read: Callable[[int, int], torch.Tensor], total: int, source: int, target: int
) -> Iterator[tuple[int, torch.Tensor]]:
    """Resamples ``read(start, stop)`` ([2, n]) block by block; equal to resampling the whole signal."""
    g = math.gcd(source, target)
    orig, new = source // g, target // g
    out_total = (total * new + orig - 1) // orig
    units = max(1, BLOCK // max(orig, new))
    width = math.ceil(_FILTER["lowpass_filter_width"] * orig / (min(orig, new) * _FILTER["rolloff"]))
    pad = (width // orig + 2) * orig
    for k in range(0, (total + orig - 1) // orig, units):
        start = k * orig
        stop = min(total, start + units * orig)
        low = max(0, start - pad)
        block = read(low, min(total, stop + pad))
        if orig != new:
            block = torchaudio.functional.resample(block, orig, new, **_FILTER)
        offset = (start - low) // orig * new
        length = min(units * new, out_total - k * new)
        yield k * new, block[:, offset : offset + length]


def _disk_tensor(path: str, count: int) -> torch.Tensor:
    """A zeroed float32 file mapped as a tensor. Allocated first: a full disk is an error, not a crash."""
    fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        os.posix_fallocate(fd, 0, count * 4)
    finally:
        os.close(fd)
    return torch.from_file(path, shared=True, size=count, dtype=torch.float32)


class _Input:
    """The decoded source: interleaved f32, read in blocks as stereo [2, n]."""

    def __init__(self, path: str, request: StemRequest) -> None:
        self.channels, self.frames = request.channels, request.frames
        try:
            self.fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
        except OSError as exc:
            raise p.RunError(p.INVALID_REQUEST, f"cannot read the input: {exc.strerror}") from exc
        try:
            if os.fstat(self.fd).st_size != self.frames * self.channels * 4:
                raise p.RunError(p.INVALID_REQUEST, "the input size does not match its frames and channels")
            digest = hashlib.sha256()
            while chunk := os.read(self.fd, 1 << 22):
                digest.update(chunk)
            if digest.hexdigest() != request.input_sha256:
                raise p.RunError(p.INVALID_REQUEST, "the input SHA-256 does not match")
        except BaseException:
            os.close(self.fd)
            raise

    def read(self, start: int, stop: int) -> torch.Tensor:
        size = (stop - start) * self.channels * 4
        data = bytearray(os.pread(self.fd, size, start * self.channels * 4))
        if len(data) != size:
            raise p.RunError(p.INVALID_REQUEST, "the input changed while it was read")
        block = torch.frombuffer(data, dtype=torch.float32).reshape(-1, self.channels).t()
        if not bool(torch.isfinite(block).all()):
            raise p.RunError(p.INVALID_REQUEST, "the input has non-finite samples")
        return block.expand(2, -1).clone()

    def close(self) -> None:
        os.close(self.fd)


def _window(length: int, chunk: int, overlap: int, first: bool, last: bool, device: str) -> torch.Tensor:
    fade = chunk // 10 if overlap > 1 else 0
    window = torch.ones(length, device=device)
    if not first:
        window[:fade] = torch.linspace(0, 1, fade, device=device)[:length]
    if not last:
        window[length - fade :] = torch.linspace(1, 0, fade, device=device)
    return window


def _reflected(mix: torch.Tensor, start: int, end: int, padding: int) -> torch.Tensor:
    """[start, end) of ``mix`` extended by ``padding`` reflected samples at both ends."""
    index = torch.arange(start - padding, end - padding).abs()
    last = mix.shape[1] - 1
    return mix[:, torch.where(index > last, 2 * last - index, index)]


def _separate_chunk(
    encoder: Any, separators: list[Any], chunk: torch.Tensor, length: int, passes: int, extend: bool
) -> Any:
    samples = chunk.shape[-1]
    chunk = chunk.unsqueeze(0)
    features = encoder(chunk)
    mode = "reflect" if extend and samples > length // 2 else "constant"
    chunk = torch.nn.functional.pad(chunk, (0, length - samples), mode=mode)
    return torch.cat([s(chunk, features, passes) for s in separators], dim=1)[0, ..., :samples]


def separate(
    request: StemRequest,
    job_dir: str,
    cancel: threading.Event,
    progress: Callable[[int], None],
    architecture: Architecture | None = None,
    chunk_seconds: int = CHUNK_SECONDS,
) -> list[dict[str, Any]]:
    """Writes the selected stems into ``job_dir`` and returns their descriptions."""
    from .stem_fission.encoder import AudioEncoder, EncoderConfig  # noqa: PLC0415
    from .stem_fission.separator import Separator, SeparatorConfig  # noqa: PLC0415

    kind = MODELS[request.model]
    arch = architecture or ARCHITECTURES[request.model]
    passes, overlap = QUALITY[request.quality]
    device = request.device
    dtype = torch.float32 if device == "cpu" else torch.bfloat16
    wanted = [f for f in request.separators if kind.residual in request.stems or set(f.stems) & set(request.stems)]
    names = [stem for f in wanted for stem in f.stems]
    finals = [os.path.join(job_dir, f"{stem}.f32") for stem in request.stems]
    source = os.path.join(job_dir, request.input_file)
    if any(os.path.lexists(path) for path in finals):
        raise p.RunError(p.INVALID_REQUEST, "a stem file already exists in the job folder")

    def check() -> None:
        if cancel.is_set():
            raise Cancelled

    audio = _Input(source, request)
    try:
        with tempfile.TemporaryDirectory(prefix="scratch-", dir=job_dir) as scratch, torch.inference_mode():
            check()
            n44 = (audio.frames * MODEL_SAMPLE_RATE + request.sample_rate - 1) // request.sample_rate
            mix = _disk_tensor(os.path.join(scratch, "mix"), 2 * n44).reshape(2, n44)
            for at, block in resample_blocks(audio.read, audio.frames, request.sample_rate, MODEL_SAMPLE_RATE):
                check()
                mix[:, at : at + block.shape[1]] = block

            encoder = load_module(AudioEncoder, EncoderConfig(**arch.encoder), request.encoder, device, dtype)
            config = SeparatorConfig(**arch.separator)
            separators = [load_module(Separator, config, f, device, dtype) for f in wanted]

            length = chunk_seconds * MODEL_SAMPLE_RATE
            hop = length // overlap
            margin = length - hop
            padding = margin if kind.extend_edges and n44 > 2 * margin else 0
            if kind.extend_edges:
                starts = list(range(0, padding + n44, hop))
            else:
                last = max(0, n44 - length)
                starts = [*range(0, last, hop), last]
            padded = n44 + 2 * padding
            totals = [_disk_tensor(os.path.join(scratch, f"t-{n}"), 2 * padded).reshape(2, padded) for n in names]
            weight = _disk_tensor(os.path.join(scratch, "weight"), padded)
            for done, start in enumerate(starts):
                check()
                end = min(start + length, padded)
                window = _window(end - start, length, overlap, start == 0, end == padded, device)
                chunk = _reflected(mix, start, end, padding).to(device)
                estimates = (
                    window * _separate_chunk(encoder, separators, chunk, length, passes, kind.extend_edges)
                ).cpu()
                if not bool(torch.isfinite(estimates).all()):
                    raise p.RunError(p.WORKER_CRASH, "the model produced a non-finite value")
                for total, estimate in zip(totals, estimates, strict=True):
                    total[:, start:end] += estimate
                weight[start:end] += window.cpu()
                progress((done + 1) * 900 // len(starts))

            def reader(total: torch.Tensor) -> Callable[[int, int], torch.Tensor]:
                return lambda a, b: total[:, padding + a : padding + b] / weight[padding + a : padding + b]

            parts = [os.path.join(scratch, f"{stem}.f32") for stem in request.stems]
            digests = [hashlib.sha256() for _ in parts]
            outputs = [open(path, "xb") for path in parts]  # noqa: SIM115 - closed below
            try:
                back = [resample_blocks(reader(t), n44, MODEL_SAMPLE_RATE, request.sample_rate) for t in totals]
                at = 0
                for blocks in zip(*back, strict=True):
                    check()
                    size = min(blocks[0][1].shape[1], audio.frames - at)
                    if size <= 0:
                        break
                    stems = {name: block[:, :size] for name, (_, block) in zip(names, blocks, strict=True)}
                    if kind.residual in request.stems:
                        stems[kind.residual] = audio.read(at, at + size) - sum(stems.values())
                    for stem, out, digest in zip(request.stems, outputs, digests, strict=True):
                        block = stems[stem]
                        if audio.channels == 1:
                            block = block.mean(0, keepdim=True)
                        data = _raw(block)
                        out.write(data)
                        digest.update(data)
                    at += size
                if at != audio.frames:
                    raise p.RunError(p.WORKER_CRASH, "a stem came out short")
            finally:
                for out in outputs:
                    out.close()
            check()
            placed: list[str] = []
            try:
                for part, final in zip(parts, finals, strict=True):
                    os.link(part, final)  # never overwrites
                    placed.append(final)
            except OSError:
                for path in placed:
                    os.unlink(path)
                raise
            return [
                {
                    "stem": stem,
                    "file": f"{stem}.f32",
                    "sha256": digest.hexdigest(),
                    "frames": audio.frames,
                    "sampleRate": request.sample_rate,
                    "channels": audio.channels,
                }
                for stem, digest in zip(request.stems, digests, strict=True)
            ]
    except OSError as exc:
        raise p.RunError(p.INVALID_REQUEST, f"job folder: {exc.strerror}") from exc
    finally:
        audio.close()


def _raw(block: torch.Tensor) -> bytes:
    """Interleaved little-endian f32 bytes of [channels, n], without numpy."""
    flat = block.t().contiguous().reshape(-1)
    return ctypes.string_at(flat.data_ptr(), flat.numel() * 4)
