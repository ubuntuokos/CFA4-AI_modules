# SPDX-License-Identifier: GPL-3.0-or-later
"""Entry point: `python -m cfa4_pytorch_worker` (started by cfa4-ai-workers, environment cleared)."""

from __future__ import annotations

import os
import sys


def main() -> int:
    os.environ.setdefault("HF_HUB_OFFLINE", "1")  # no network in a worker
    os.environ.setdefault("TRANSFORMERS_OFFLINE", "1")
    # stdout is the protocol channel: keep a private copy and send everything else to stderr.
    out = os.fdopen(os.dup(1), "w", buffering=1, encoding="utf-8")
    os.dup2(2, 1)
    sys.stdout = sys.stderr
    from .torch_backend import TorchBackend  # noqa: PLC0415
    from .worker import serve  # noqa: PLC0415

    return serve(sys.stdin.buffer, out, TorchBackend())


if __name__ == "__main__":
    sys.exit(main())
