# SPDX-License-Identifier: GPL-3.0-or-later
"""Pickle -> safetensors converter (CFA4-MODEL-MANAGER-001 15.3/F, ST-6).

Run once per file as ``python -I convert.py SOURCE OUTPUT``, only through ``cfa4-convert-launch``
(no network, no program start, the source read-only, only OUTPUT writable). It loads with
``weights_only=True``: what that refuses is not converted. The last line of stdout is one JSON
report; the caller checks the output against it on its own.
"""

from __future__ import annotations

import ctypes
import hashlib
import json
import sys
from typing import Any

MAX_TENSORS = 131_072
MAX_NAME_BYTES = 1024
MAX_DIMS = 16
MAX_DEPTH = 8
MAX_LISTED = 256
CHUNK = 1 << 24
# torch element type -> safetensors dtype code; anything else is not converted.
DTYPES = {
    "bool": "BOOL",
    "uint8": "U8",
    "int8": "I8",
    "int16": "I16",
    "uint16": "U16",
    "int32": "I32",
    "uint32": "U32",
    "int64": "I64",
    "uint64": "U64",
    "float16": "F16",
    "bfloat16": "BF16",
    "float32": "F32",
    "float64": "F64",
    "complex64": "C64",
}
# The wrappers training tools put around a state dict.
WRAPPERS = ("state_dict", "model_state_dict", "model", "weights")


class Refused(Exception):
    """The file cannot be converted; the message says why."""


def flatten(node: dict[Any, Any], prefix: str, depth: int, out: dict[str, Any], dropped: list[str], torch: Any) -> None:
    """Tensors of nested dicts under dotted names; other values are listed as dropped."""
    if depth > MAX_DEPTH:
        raise Refused("the dictionaries are nested too deeply")
    for key, value in node.items():
        if not isinstance(key, (str, int)):
            raise Refused("a key is neither text nor a number")
        name = f"{prefix}{key}"
        if len(name.encode("utf-8", "replace")) > MAX_NAME_BYTES or name == "__metadata__":
            raise Refused("a tensor name is not allowed")
        if isinstance(value, torch.Tensor):
            if name in out:
                raise Refused(f"two tensors are named {name}")
            if len(out) >= MAX_TENSORS:
                raise Refused("too many tensors")
            out[name] = value
        elif isinstance(value, dict):
            flatten(value, f"{name}.", depth + 1, out, dropped, torch)
        else:
            dropped.append(name)


def digest(tensor: Any, torch: Any) -> str:
    """SHA-256 of the bytes of a contiguous CPU tensor."""
    raw = tensor.reshape(-1).view(torch.uint8)
    size = raw.numel()
    h = hashlib.sha256()
    if size:
        address = raw.data_ptr()
        for at in range(0, size, CHUNK):
            h.update(ctypes.string_at(address + at, min(CHUNK, size - at)))
    return h.hexdigest()


def prepare(loaded: Any, torch: Any) -> tuple[dict[str, Any], list[str], list[str]]:
    """The tensors to write (each with its own memory), the shared ones and the dropped entries."""
    if not isinstance(loaded, dict):
        raise Refused("the file holds no dictionary of tensors")
    for key in WRAPPERS:
        inner = loaded.get(key)
        if isinstance(inner, dict):
            dropped = [str(k) for k in loaded if k != key]
            loaded = inner
            break
    else:
        dropped = []
    found: dict[str, Any] = {}
    flatten(loaded, "", 1, found, dropped, torch)
    if not found:
        raise Refused("the file holds no tensor")
    out: dict[str, Any] = {}
    shared: list[str] = []
    seen: set[int] = set()
    for name, tensor in found.items():
        if (
            tensor.layout != torch.strided
            or tensor.is_quantized
            or tensor.device.type != "cpu"
            or tensor.ndim > MAX_DIMS
        ):
            raise Refused(f"the tensor {name} cannot be stored in safetensors")
        if str(tensor.dtype).removeprefix("torch.") not in DTYPES:
            raise Refused(f"the element type of {name} cannot be stored in safetensors")
        tensor = tensor.detach().resolve_conj().resolve_neg()
        address = tensor.untyped_storage().data_ptr() if tensor.numel() else 0
        copy = tensor.contiguous()
        if address and address in seen:
            shared.append(name)
            copy = tensor.clone(memory_format=torch.contiguous_format)
        elif copy.numel() and copy.untyped_storage().nbytes() != copy.numel() * copy.element_size():
            # a view into a larger buffer: write only its own values
            copy = copy.clone(memory_format=torch.contiguous_format)
        seen.add(address)
        out[name] = copy
    return out, shared, dropped


def convert(source: str, output: str) -> dict[str, Any]:
    import torch
    from safetensors.torch import save_file

    try:
        loaded = torch.load(source, map_location="cpu", weights_only=True, mmap=True)
    except RuntimeError as error:
        # the old, non-zip format cannot be mapped
        if "mmap" not in str(error):
            raise
        loaded = torch.load(source, map_location="cpu", weights_only=True)
    tensors, shared, dropped = prepare(loaded, torch)
    listed = [
        {
            "name": name,
            "dtype": DTYPES[str(t.dtype).removeprefix("torch.")],
            "shape": list(t.shape),
            "sha256": digest(t, torch),
        }
        for name, t in tensors.items()
    ]
    save_file(tensors, output, metadata={"format": "pt"})
    return {
        "ok": True,
        "torch": torch.__version__,
        "tensors": listed,
        "shared": shared[:MAX_LISTED],
        "dropped": dropped[:MAX_LISTED],
    }


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        report: dict[str, Any] = {"ok": False, "error": "usage: convert.py SOURCE OUTPUT"}
    else:
        try:
            report = convert(argv[0], argv[1])
        except Exception as error:  # every failure becomes a report, never a traceback
            report = {"ok": False, "error": str(error)[:2000] or type(error).__name__}
    print(json.dumps(report))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
