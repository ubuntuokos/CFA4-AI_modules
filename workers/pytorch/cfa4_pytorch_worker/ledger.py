# SPDX-License-Identifier: GPL-3.0-or-later
"""Per-GPU VRAM ledger (AI-F6-2). Pure Python: no torch import, testable without a GPU."""

from __future__ import annotations

from collections.abc import Callable


class VramRefused(Exception):
    """The request does not fit; the worker answers `out_of_memory`. Never a silent fallback."""


class VramLedger:
    """Counts the bytes this worker holds per device and refuses what does not fit.

    `free_bytes(device)` is the physical free memory (None when unknown, e.g. CPU).
    A `budget` (bytes the Job Manager granted on that device) caps the worker below the physical free memory.
    """

    def __init__(self, free_bytes: Callable[[str], int | None]) -> None:
        self._free_bytes = free_bytes
        self._held: dict[str, int] = {}

    def held(self, device: str) -> int:
        return self._held.get(device, 0)

    def reserve(self, device: str, need: int, budget: int | None) -> None:
        if need < 0:
            raise VramRefused("negative reservation")
        if budget is not None and self.held(device) + need > budget:
            raise VramRefused(f"{device}: {need} bytes more would pass the granted budget of {budget} bytes")
        free = self._free_bytes(device)
        if free is not None and need > free:
            raise VramRefused(f"{device}: {need} bytes needed, {free} bytes free")
        self._held[device] = self.held(device) + need

    def release(self, device: str, amount: int) -> None:
        left = self.held(device) - max(amount, 0)
        if left > 0:
            self._held[device] = left
        else:
            self._held.pop(device, None)
