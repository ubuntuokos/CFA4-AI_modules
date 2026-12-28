#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""stage-llm.sh on a synthetic worker and engine tree (offline, nothing is built)."""

from __future__ import annotations

import hashlib
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

STAGE = Path(__file__).resolve().parent / "stage-llm.sh"
LIB = "usr/lib/cfa4/llm-engine"
DOC = "usr/share/doc/cfa4-llm-engine"


def script(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    path.chmod(0o755)


@unittest.skipUnless(shutil.which("dpkg-deb"), "dpkg-deb is needed")
class StageLlm(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.worker = self.tmp / "cfa4-llm-worker"
        self.engine = self.tmp / "engine"
        script(self.worker)
        script(self.engine / LIB / "llama-server")
        (self.engine / LIB / "libx.so").symlink_to("llama-server")
        (self.engine / DOC).mkdir(parents=True)
        for name in ("sbom.cdx.json", "LICENSE-llama.cpp", "LICENSE-openset-llm"):
            (self.engine / DOC / name).write_text("x\n", encoding="utf-8")
        digest = hashlib.sha256((self.engine / LIB / "llama-server").read_bytes()).hexdigest()
        (self.engine / DOC / "SHA256SUMS").write_text(f"{digest}  ./llama-server\n", encoding="utf-8")

    def stage(self, out: str) -> subprocess.CompletedProcess[str]:
        cmd = [
            "bash",
            str(STAGE),
            "--worker",
            str(self.worker),
            "--engine",
            str(self.engine),
            "--out",
            str(self.tmp / out),
        ]
        return subprocess.run(cmd, capture_output=True, text=True, check=False)

    def test_package_holds_worker_engine_and_licences_and_is_reproducible(self) -> None:
        debs = []
        for out in ("a", "b"):
            run = self.stage(out)
            self.assertEqual(run.returncode, 0, run.stderr)
            debs.append(next((self.tmp / out).glob("cfa4-llm_*_amd64.deb")))
        self.assertEqual(debs[0].read_bytes(), debs[1].read_bytes())
        listing = subprocess.run(["dpkg-deb", "-c", str(debs[0])], capture_output=True, text=True, check=True).stdout
        for path in (
            "usr/lib/cfa4/ai/cfa4-llm-worker",
            f"{LIB}/llama-server",
            f"{LIB}/libx.so ->",
            f"{DOC}/sbom.cdx.json",
        ):
            self.assertIn(path, listing)
        self.assertNotIn(".gguf", listing)

    def test_gpu_measurement_build_is_refused(self) -> None:
        script(self.engine / LIB / "libggml-vulkan.so")
        run = self.stage("v")
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("measurement build", run.stderr)

    def test_changed_engine_is_refused(self) -> None:
        (self.engine / LIB / "llama-server").write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
        run = self.stage("c")
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("does not match", run.stderr)


if __name__ == "__main__":
    unittest.main()
