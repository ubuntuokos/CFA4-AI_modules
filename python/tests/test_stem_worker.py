"""Stem separation in the PyTorch worker (audio master plan 18, S2).

The request and protocol tests need no torch. The engine tests build tiny random networks of the
released shapes in the test itself (no downloaded weights, no network); they run where torch,
torchaudio and safetensors are installed (`workers/pytorch` environment, a CPU wheel is enough).
"""

from __future__ import annotations

import hashlib
import importlib
import io
import json
import struct
import sys
import threading
from pathlib import Path
from typing import Any

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "workers" / "pytorch"))
p: Any = importlib.import_module("cfa4_pytorch_worker.protocol")
r: Any = importlib.import_module("cfa4_pytorch_worker.stem_request")
w: Any = importlib.import_module("cfa4_pytorch_worker.worker")

H = "1" * 64
SEPARATE = ("vocals", "drums", "bass", "other")


def request(model: str = "stem-fission-v1-large", **over: Any) -> dict[str, Any]:
    kind = r.MODELS[model]
    raw: dict[str, Any] = {
        "jobId": "job-1",
        "operation": kind.operation,
        "profile": "balanced",
        "quality": "medium",
        "device": "cpu",
        "package": {
            "model": model,
            "encoder": {"path": "/m/encoder.safetensors", "sha256": H},
            "separators": [{"path": f"/m/{s[0]}.safetensors", "sha256": H, "stems": list(s)} for s in kind.separators],
        },
        "licenseAccepted": True,
        "input": {
            "file": "input.f32",
            "sha256": H,
            "sourceSha256": H,
            "sampleRate": 48_000,
            "channels": 2,
            "frames": 10,
        },
        "stems": list(r.OPERATION_STEMS[kind.operation]),
    }
    raw.update(over)
    return raw


def test_the_request_of_the_rust_contract_parses() -> None:
    req = r.parse(request())
    assert req.stems == SEPARATE
    assert [f.stems for f in req.separators] == [("vocals",), ("drums",), ("bass",)]


@pytest.mark.parametrize(
    ("change", "kind"),
    [
        ({"licenseAccepted": False}, p.LICENSE_MISSING),
        ({"surprise": 1}, p.INVALID_REQUEST),
        ({"device": "auto"}, p.INVALID_REQUEST),
        ({"quality": []}, p.INVALID_REQUEST),
        ({"stems": []}, p.INVALID_REQUEST),
        ({"stems": ["reverb"]}, p.INVALID_REQUEST),
        ({"stems": ["bass", "bass"]}, p.INVALID_REQUEST),
        ({"operation": "dereverb"}, p.INVALID_REQUEST),
        ({"jobId": "../x"}, p.INVALID_REQUEST),
    ],
)
def test_hostile_requests_are_refused(change: dict[str, Any], kind: str) -> None:
    with pytest.raises(p.RunError) as err:
        r.parse(request(**change))
    assert err.value.kind == kind


@pytest.mark.parametrize("bad", [{"channels": 6}, {"frames": 0}, {"file": "../input"}, {"sampleRate": 1}])
def test_hostile_input_descriptions_are_refused(bad: dict[str, Any]) -> None:
    raw = request()
    raw["input"].update(bad)
    with pytest.raises(p.RunError):
        r.parse(raw)


def test_swapped_separators_are_refused() -> None:
    raw = request()
    files = raw["package"]["separators"]
    files[1], files[2] = files[2], files[1]
    with pytest.raises(p.RunError):
        r.parse(raw)


class Cancelled(Exception):
    pass


class WaitingBackend:
    """A stem run that lasts until it is cancelled."""

    def device_available(self, device: str) -> bool:
        return True

    def free_bytes(self, device: str) -> int | None:
        return None

    def is_oom(self, exc: BaseException) -> bool:
        return False

    def run_stems(self, req: Any, job_dir: str, cancel: threading.Event, progress: Any) -> dict[str, Any]:
        progress(1)
        if cancel.wait(10):
            raise Cancelled
        return {}


def lines(*messages: dict[str, Any]) -> io.BytesIO:
    return io.BytesIO(b"".join(json.dumps(m).encode() + b"\n" for m in messages))


def serve(backend: Any, *messages: dict[str, Any]) -> list[dict[str, Any]]:
    out = io.StringIO()
    assert w.serve(lines(*messages), out, backend) == 0
    return [json.loads(line) for line in out.getvalue().splitlines()]


def test_a_cancel_during_a_stem_run_is_answered_with_cancelled(tmp_path: Path) -> None:
    run = {"type": "run", "jobId": "j", "seed": 0, "params": {"jobDir": str(tmp_path)}, "input": request()}
    got = serve(WaitingBackend(), run, {"type": "cancel"}, {"type": "shutdown"})
    assert [m["type"] for m in got] == ["ready", "progress", "cancelled"]


def test_a_stem_run_needs_an_existing_absolute_job_folder() -> None:
    run = {"type": "run", "jobId": "j", "seed": 0, "params": {"jobDir": "relative"}, "input": request()}
    got = serve(WaitingBackend(), run)
    assert got[-1]["kind"] == p.INVALID_REQUEST


# --- the engine, with tiny random networks -------------------------------------------------------

ENCODER = {"dim": 128, "depth": 2}
SEPARATOR = {
    "stems": 1,
    "dim": 64,
    "heads": 1,
    "bands": 8,
    "spectral_dim": 16,
    "spectral_heads": 2,
    "feature_layers": 3,
}


@pytest.fixture
def torch_env() -> Any:
    torch = pytest.importorskip("torch")
    pytest.importorskip("torchaudio")
    pytest.importorskip("safetensors")
    torch.manual_seed(1)
    return torch


def engine() -> Any:
    return importlib.import_module("cfa4_pytorch_worker.stem_engine")


def model_file(torch: Any, module: Any, path: Path) -> dict[str, str]:
    save_file = importlib.import_module("safetensors.torch").save_file

    with torch.no_grad():
        for tensor in module.parameters():
            tensor.add_(torch.randn_like(tensor) * 0.02)
    save_file(module.state_dict(), str(path))
    return {"path": str(path), "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}


def job(
    torch: Any, folder: Path, model: str, rate: int, channels: int, frames: int, **over: Any
) -> tuple[Any, Any, Any]:
    enc: Any = importlib.import_module("cfa4_pytorch_worker.stem_fission.encoder")
    sep: Any = importlib.import_module("cfa4_pytorch_worker.stem_fission.separator")
    kind = r.MODELS[model]
    config = dict(SEPARATOR, strides=(1, 2, 1))
    config["stems"] = len(kind.separators[0])
    if model == "stem-fission-v1-large":
        config["refinement_passes"] = 1
    models = folder / "models"
    models.mkdir()
    encoder = model_file(torch, enc.AudioEncoder(enc.EncoderConfig(**ENCODER)), models / "encoder.safetensors")
    separators = [
        dict(
            model_file(torch, sep.Separator(sep.SeparatorConfig(**config)), models / f"{s[0]}.safetensors"),
            stems=list(s),
        )
        for s in kind.separators
    ]
    jobdir = folder / "job"
    jobdir.mkdir()
    audio = torch.rand(frames, channels) - 0.5
    data = struct.pack(f"<{frames * channels}f", *audio.reshape(-1).tolist())
    (jobdir / "input.f32").write_bytes(data)
    raw = request(model, **over)
    raw["package"].update(encoder=encoder, separators=separators)
    raw["input"].update(sha256=hashlib.sha256(data).hexdigest(), sampleRate=rate, channels=channels, frames=frames)
    arch = engine().Architecture(ENCODER, config)
    return r.parse(raw), arch, jobdir


def samples(torch: Any, path: Path, channels: int) -> Any:
    data = path.read_bytes()
    return torch.tensor(struct.unpack(f"<{len(data) // 4}f", data)).reshape(-1, channels)


def run(request_: Any, arch: Any, jobdir: Path, cancel: threading.Event | None = None, progress: Any = None) -> Any:
    return engine().separate(request_, str(jobdir), cancel or threading.Event(), progress or (lambda _: None), arch, 1)


@pytest.mark.parametrize(("rate", "channels"), [(44_100, 2), (48_000, 1)])
def test_the_four_stems_add_up_to_the_source(torch_env: Any, tmp_path: Path, rate: int, channels: int) -> None:
    torch = torch_env
    frames = rate * 5 // 2 + 7
    req, arch, jobdir = job(torch, tmp_path, "stem-fission-v1-large", rate, channels, frames)
    source = (jobdir / "input.f32").read_bytes()
    seen: list[int] = []
    outputs = run(req, arch, jobdir, progress=seen.append)
    assert [o["stem"] for o in outputs] == list(SEPARATE)
    total: Any = sum(samples(torch, jobdir / o["file"], channels) for o in outputs)
    assert total.shape == (frames, channels)
    assert float((total - samples(torch, jobdir / "input.f32", channels)).abs().max()) < 1e-5
    for o in outputs:
        assert o["frames"] == frames and o["channels"] == channels and o["sampleRate"] == rate
        assert o["sha256"] == hashlib.sha256((jobdir / o["file"]).read_bytes()).hexdigest()
    assert (jobdir / "input.f32").read_bytes() == source
    assert seen == sorted(seen) and seen[-1] == 900
    assert sorted(f.name for f in jobdir.iterdir()) == sorted(["input.f32", *(o["file"] for o in outputs)])


def test_one_selected_stem_writes_only_that_stem(torch_env: Any, tmp_path: Path) -> None:
    req, arch, jobdir = job(torch_env, tmp_path, "stem-fission-v1-small", 44_100, 2, 30_000, stems=["bass"])
    assert [o["stem"] for o in run(req, arch, jobdir)] == ["bass"]
    assert sorted(f.name for f in jobdir.iterdir()) == ["bass.f32", "input.f32"]


def test_dereverb_gives_the_dry_voice_and_the_rest(torch_env: Any, tmp_path: Path) -> None:
    torch = torch_env
    req, arch, jobdir = job(torch, tmp_path, "stem-fission-dereverb-v1-large", 44_100, 2, 100_000)
    dry, reverb = run(req, arch, jobdir)
    total = samples(torch, jobdir / dry["file"], 2) + samples(torch, jobdir / reverb["file"], 2)
    assert float((total - samples(torch, jobdir / "input.f32", 2)).abs().max()) < 1e-5


def test_a_cancel_leaves_no_partial_output(torch_env: Any, tmp_path: Path) -> None:
    req, arch, jobdir = job(torch_env, tmp_path, "stem-fission-v1-large", 44_100, 2, 100_000)
    cancel = threading.Event()
    with pytest.raises(engine().Cancelled):
        run(req, arch, jobdir, cancel, lambda _: cancel.set())
    assert [f.name for f in jobdir.iterdir()] == ["input.f32"]


def test_wrong_files_are_refused_and_nothing_is_overwritten(torch_env: Any, tmp_path: Path) -> None:
    req, arch, jobdir = job(torch_env, tmp_path, "stem-fission-v1-large", 44_100, 2, 5_000)
    (jobdir / "vocals.f32").write_bytes(b"mine")
    with pytest.raises(p.RunError):
        run(req, arch, jobdir)
    assert (jobdir / "vocals.f32").read_bytes() == b"mine"
    (jobdir / "vocals.f32").unlink()
    Path(req.encoder.path).write_bytes(b"not the model")
    with pytest.raises(p.RunError) as err:
        run(req, arch, jobdir)
    assert err.value.kind == p.MODEL_INTEGRITY
    (jobdir / "input.f32").write_bytes(b"\x00" * 40_000)
    with pytest.raises(p.RunError) as err:
        run(req, arch, jobdir)
    assert err.value.kind == p.INVALID_REQUEST
    assert [f.name for f in jobdir.iterdir()] == ["input.f32"]


@pytest.mark.parametrize(("source", "target"), [(48_000, 44_100), (44_100, 96_000), (22_050, 44_100)])
def test_block_resampling_equals_resampling_the_whole_signal(
    torch_env: Any, monkeypatch: pytest.MonkeyPatch, source: int, target: int
) -> None:
    torch = torch_env
    module = engine()
    monkeypatch.setattr(module, "BLOCK", 4_000)
    audio = torch.rand(2, 50_001) - 0.5
    whole = module.torchaudio.functional.resample(audio, source, target, **module._FILTER)
    parts = list(module.resample_blocks(lambda a, b: audio[:, a:b], audio.shape[1], source, target))
    assert len(parts) > 1
    joined = torch.cat([block for _, block in parts], dim=1)
    assert joined.shape == whole.shape
    assert float((joined - whole).abs().max()) < 1e-6
