# SPDX-License-Identifier: GPL-3.0-or-later
"""The stem job request (audio master plan 18): the worker side of `cfa4_audio_pipeline::stems`.

No torch here. Every field is hostile; unknown fields are refused.
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from typing import Any

from . import protocol as p

MODEL_SAMPLE_RATE = 44_100
MIN_SAMPLE_RATE = 8_000
MAX_SAMPLE_RATE = 384_000
MAX_FRAMES = 1 << 40
QUALITY = {"medium": (1, 2), "high": (3, 2), "highest": (3, 4)}  # (refinement passes, chunk overlap)
PROFILES = ("quality", "balanced", "fast", "dereverb")
_HEX64 = re.compile(r"^[0-9a-f]{64}$")
_NAME = re.compile(r"^[A-Za-z0-9_-][A-Za-z0-9_.-]{0,127}$")
_DEVICE = re.compile(r"^(cpu|cuda:[0-9]{1,2})$")


@dataclass(frozen=True)
class ModelKind:
    """What a released model does: its operation, separator files (with their stems) and residual."""

    operation: str
    separators: tuple[tuple[str, ...], ...]
    residual: str | None
    extend_edges: bool


MODELS = {
    "stem-fission-v1-large": ModelKind("separate", (("vocals",), ("drums",), ("bass",)), "other", True),
    "stem-fission-v1-small": ModelKind("separate", (("drums", "bass", "other", "vocals"),), None, True),
    "stem-fission-dereverb-v1-large": ModelKind("dereverb", (("vocals",),), "reverb", False),
}
OPERATION_STEMS = {"separate": ("vocals", "drums", "bass", "other"), "dereverb": ("vocals", "reverb")}


@dataclass(frozen=True)
class ModelFile:
    path: str
    sha256: str
    stems: tuple[str, ...] = ()


@dataclass(frozen=True)
class StemRequest:
    job_id: str
    model: str
    quality: str
    device: str
    encoder: ModelFile
    separators: tuple[ModelFile, ...]
    input_file: str
    input_sha256: str
    sample_rate: int
    channels: int
    frames: int
    stems: tuple[str, ...]


def _bad(message: str) -> p.RunError:
    return p.RunError(p.INVALID_REQUEST, message)


def _object(value: Any, keys: set[str], what: str) -> dict[str, Any]:
    if not isinstance(value, dict) or set(value) != keys:
        raise _bad(f"{what} needs exactly the fields {sorted(keys)}")
    return value


def _match(value: Any, pattern: re.Pattern[str], what: str) -> str:
    if not isinstance(value, str) or not pattern.fullmatch(value):
        raise _bad(f"bad {what}")
    return value


def _int(value: Any, what: str, lo: int, hi: int) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or not lo <= value <= hi:
        raise _bad(f"{what} must be an integer in {lo}..{hi}")
    return value


def _path(value: Any) -> str:
    if not isinstance(value, str) or not value:
        raise p.RunError(p.MODEL_INTEGRITY, "a model file is not installed")
    return value


def parse(raw: Any) -> StemRequest:
    top = _object(
        raw,
        {"jobId", "operation", "profile", "quality", "device", "package", "licenseAccepted", "input", "stems"},
        "the request",
    )
    if top["licenseAccepted"] is not True:
        raise p.RunError(p.LICENSE_MISSING, "the model's terms are not accepted")
    if top["profile"] not in PROFILES or not isinstance(top["quality"], str) or top["quality"] not in QUALITY:
        raise _bad("unknown profile or quality")
    package = _object(top["package"], {"model", "encoder", "separators"}, "package")
    model = package["model"]
    if not isinstance(model, str) or model not in MODELS:
        raise _bad("unknown model")
    kind = MODELS[model]
    if top["operation"] != kind.operation:
        raise _bad("the model does not do this operation")
    enc = _object(package["encoder"], {"path", "sha256"}, "encoder")
    encoder = ModelFile(_path(enc["path"]), _match(enc["sha256"], _HEX64, "SHA-256"))
    files = package["separators"]
    if not isinstance(files, list) or len(files) != len(kind.separators):
        raise _bad("the separators do not match the model")
    separators = []
    for item, stems in zip(files, kind.separators, strict=True):
        f = _object(item, {"path", "sha256", "stems"}, "separator")
        if f["stems"] != list(stems):
            raise _bad("the separators do not match the model")
        separators.append(ModelFile(_path(f["path"]), _match(f["sha256"], _HEX64, "SHA-256"), stems))
    selected = top["stems"]
    allowed = OPERATION_STEMS[kind.operation]
    if (
        not isinstance(selected, list)
        or not selected
        or any(s not in allowed for s in selected)
        or len(set(selected)) != len(selected)
    ):
        raise _bad("bad stem selection")
    inp = _object(top["input"], {"file", "sha256", "sourceSha256", "sampleRate", "channels", "frames"}, "input")
    _match(inp["sourceSha256"], _HEX64, "SHA-256")
    channels = _int(inp["channels"], "channels", 0, 65_535)
    if channels not in (1, 2):
        raise _bad(f"only mono and stereo input is supported, got {channels} channels")
    return StemRequest(
        job_id=_match(top["jobId"], _NAME, "job id"),
        model=model,
        quality=top["quality"],
        device=_match(top["device"], _DEVICE, "device"),
        encoder=encoder,
        separators=tuple(separators),
        input_file=_match(inp["file"], _NAME, "file name"),
        input_sha256=_match(inp["sha256"], _HEX64, "SHA-256"),
        sample_rate=_int(inp["sampleRate"], "sampleRate", MIN_SAMPLE_RATE, MAX_SAMPLE_RATE),
        channels=channels,
        frames=_int(inp["frames"], "frames", 1, MAX_FRAMES),
        stems=tuple(selected),
    )
