# SPDX-License-Identifier: GPL-3.0-or-later
"""The torch side (AI-F6-2). torch and safetensors are imported here only."""

from __future__ import annotations

from typing import Any


class TorchBackend:
    def __init__(self) -> None:
        import torch  # noqa: PLC0415 - heavy import, only in the real worker

        self._t = torch

    def device_available(self, device: str) -> bool:
        t = self._t
        if not device.startswith("cuda:"):
            return device == "cpu"
        return bool(t.cuda.is_available()) and int(device[5:]) < t.cuda.device_count()

    def free_bytes(self, device: str) -> int | None:
        if not device.startswith("cuda:"):
            return None
        free, _total = self._t.cuda.mem_get_info(int(device[5:]))
        return int(free)

    def load(self, blob: bytes, arch: str, device: str) -> Any:
        from safetensors.torch import load as load_safetensors  # noqa: PLC0415 - bytes in, never pickle

        tensors = load_safetensors(blob)
        if arch != "linear_relu":
            raise ValueError("unknown arch")
        weight, bias = tensors.get("weight"), tensors.get("bias")
        if weight is None or bias is None or weight.dim() != 2 or bias.dim() != 1 or weight.shape[0] != bias.shape[0]:
            raise ValueError("linear_relu needs 'weight' [out,in] and 'bias' [out]")
        return {
            "weight": weight.to(device=device, dtype=self._t.float32),
            "bias": bias.to(device=device, dtype=self._t.float32),
        }

    def weight_bytes(self, model: Any) -> int:
        return int(sum(t.numel() * t.element_size() for t in model.values()))

    def run(self, model: Any, shape: tuple[int, ...], data: list[float], device: str, seed: int) -> list[float]:
        t = self._t
        t.manual_seed(seed % (1 << 63))
        with t.inference_mode():
            x = t.tensor(data, dtype=t.float32, device=device).reshape(shape)
            y = t.relu(t.nn.functional.linear(x, model["weight"], model["bias"]))
            return [float(v) for v in y.flatten().cpu().tolist()]

    def unload(self, model: Any, device: str) -> None:
        model.clear()
        if device.startswith("cuda:"):
            self._t.cuda.empty_cache()

    def is_oom(self, exc: BaseException) -> bool:
        oom = getattr(self._t.cuda, "OutOfMemoryError", None)
        return oom is not None and isinstance(exc, oom)

    def run_stems(self, request: Any, job_dir: str, cancel: Any, progress: Any) -> dict[str, Any]:
        from .stem_engine import separate  # noqa: PLC0415 - torchaudio only for stem jobs

        try:
            outputs = separate(request, job_dir, cancel, progress)
        finally:
            if request.device.startswith("cuda:"):
                self._t.cuda.empty_cache()
        return {
            "jobId": request.job_id,
            "device": request.device,
            "runtimeVersion": f"torch-{self._t.__version__}",
            "outputs": outputs,
        }
