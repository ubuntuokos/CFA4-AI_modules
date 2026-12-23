#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""stage-onnx-worker.sh on a synthetic worker and a synthetic ONNX Runtime archive (X6, offline).

Nothing is built or downloaded: the worker is a shell script that answers the protocol's `ready` line, and the
"library" is a small file; the pins come from a test env file that matches the synthetic archive.
"""

from __future__ import annotations

import hashlib
import io
import shutil
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
STAGE = HERE / "stage-onnx-worker.sh"
REAL_PINS = HERE.parents[1] / "packaging" / "onnxruntime-version.env"
VERSION = "9.9.9"
TOP = f"onnxruntime-linux-x64-{VERSION}"
LIB = f"{TOP}/lib/libonnxruntime.so.{VERSION}"
FAKE_WORKER = '#!/bin/sh\nread line\necho \'{"type":"ready","protocol":1}\'\n'


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def archive(lib: bytes) -> bytes:
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tar:
        for name, data in ((LIB, lib), (f"{TOP}/LICENSE", b"MIT License\n"), (f"{TOP}/ThirdPartyNotices.txt", b"notices\n")):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    return buf.getvalue()


@unittest.skipUnless(shutil.which("bash") and shutil.which("tar"), "bash and tar are needed")
class StageOnnxWorkerTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)
        self.lib = b"fake libonnxruntime\n"
        self.archive = archive(self.lib)
        self.runtime = self.dir / "ort.tgz"
        self.runtime.write_bytes(self.archive)
        self.worker = self.dir / "worker"
        self.worker.write_text(FAKE_WORKER, encoding="utf-8")
        self.worker.chmod(0o755)
        self.env = self.dir / "pins.env"
        self.write_env(lib_sha=sha(self.lib))

    def write_env(self, lib_sha: str, archive_sha: str | None = None) -> None:
        self.env.write_text(
            "\n".join(
                [
                    f"CFA4_ONNXRUNTIME_VERSION={VERSION}",
                    "CFA4_ONNXRUNTIME_URL=https://example.invalid/ort.tgz",
                    f"CFA4_ONNXRUNTIME_ARCHIVE_SHA256={archive_sha or sha(self.archive)}",
                    f"CFA4_ONNXRUNTIME_ARCHIVE_BYTES={len(self.archive)}",
                    f"CFA4_ONNXRUNTIME_LIB_PATH={LIB}",
                    f"CFA4_ONNXRUNTIME_LIB_SHA256={lib_sha}",
                    f"CFA4_ONNXRUNTIME_LIB_BYTES={len(self.lib)}",
                    "CFA4_ONNXRUNTIME_LICENSE=MIT",
                    "CFA4_ONNXRUNTIME_SOURCE_DATE_EPOCH=1791417600",
                    "",
                ]
            ),
            encoding="utf-8",
        )

    def run_stage(self, out: str, *extra: str, worker: Path | None = None) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["bash", str(STAGE), "--worker", str(worker or self.worker), "--out", str(self.dir / out), "--env", str(self.env), *extra],
            capture_output=True,
            text=True,
            check=False,
        )

    def test_the_real_pins_are_complete_and_consistent(self) -> None:
        pins = dict(line.split("=", 1) for line in REAL_PINS.read_text(encoding="utf-8").splitlines() if "=" in line and not line.startswith("#"))
        for key in (
            "CFA4_ONNXRUNTIME_VERSION", "CFA4_ONNXRUNTIME_URL", "CFA4_ONNXRUNTIME_ARCHIVE_SHA256", "CFA4_ONNXRUNTIME_ARCHIVE_BYTES",
            "CFA4_ONNXRUNTIME_LIB_PATH", "CFA4_ONNXRUNTIME_LIB_SHA256", "CFA4_ONNXRUNTIME_LIB_BYTES", "CFA4_ONNXRUNTIME_LICENSE",
            "CFA4_ONNXRUNTIME_SOURCE_DATE_EPOCH",
        ):
            self.assertIn(key, pins)
        self.assertEqual(len(pins["CFA4_ONNXRUNTIME_ARCHIVE_SHA256"]), 64)
        self.assertEqual(len(pins["CFA4_ONNXRUNTIME_LIB_SHA256"]), 64)
        self.assertIn(pins["CFA4_ONNXRUNTIME_VERSION"], pins["CFA4_ONNXRUNTIME_URL"])
        self.assertNotIn("latest", pins["CFA4_ONNXRUNTIME_URL"])

    def test_the_worker_alone_is_staged_without_the_runtime_library(self) -> None:
        r = self.run_stage("alone")
        self.assertEqual(r.returncode, 0, r.stderr)
        stage = self.dir / "alone" / "stage"
        self.assertTrue((stage / "usr/lib/cfa4/ai/cfa4-ai-onnx-worker").is_file())
        self.assertFalse(list(stage.glob("usr/lib/cfa4/onnxruntime-*")))
        self.assertFalse(list((self.dir / "alone").glob("cfa4-onnxruntime*")))

    def test_the_runtime_is_staged_with_licences_provenance_and_the_launcher_env(self) -> None:
        r = self.run_stage("full", "--runtime", str(self.runtime))
        self.assertEqual(r.returncode, 0, r.stderr)
        rt = self.dir / "full" / "stage" / f"usr/lib/cfa4/onnxruntime-{VERSION}"
        self.assertEqual((rt / f"lib/libonnxruntime.so.{VERSION}").read_bytes(), self.lib)
        self.assertTrue((rt / "LICENSES/onnxruntime-LICENSE.txt").is_file())
        self.assertTrue((rt / "LICENSES/onnxruntime-ThirdPartyNotices.txt").is_file())
        env = (rt / "RUNTIME.env").read_text(encoding="utf-8")
        self.assertIn(f"ORT_DYLIB_PATH=lib/libonnxruntime.so.{VERSION}", env)
        self.assertIn(f"ORT_DYLIB_SHA256={sha(self.lib)}", env)
        self.assertIn("MIT", (rt / "BUILDINFO.json").read_text(encoding="utf-8"))

    def test_a_runtime_archive_that_does_not_match_its_pin_is_refused(self) -> None:
        self.write_env(lib_sha=sha(self.lib), archive_sha="0" * 64)
        r = self.run_stage("badarchive", "--runtime", str(self.runtime))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("pinned SHA-256", r.stderr)

    def test_a_library_that_does_not_match_its_pin_is_refused(self) -> None:
        self.write_env(lib_sha="1" * 64)
        r = self.run_stage("badlib", "--runtime", str(self.runtime))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("pinned SHA-256", r.stderr)

    def test_a_worker_that_does_not_answer_ready_is_refused(self) -> None:
        bad = self.dir / "bad-worker"
        bad.write_text("#!/bin/sh\necho nope\n", encoding="utf-8")
        bad.chmod(0o755)
        r = self.run_stage("badworker", worker=bad)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("ready", r.stderr)

    def test_the_tarball_is_deterministic_and_holds_no_gpu_library(self) -> None:
        self.assertEqual(self.run_stage("a", "--runtime", str(self.runtime)).returncode, 0)
        self.assertEqual(self.run_stage("b", "--runtime", str(self.runtime)).returncode, 0)
        first = next((self.dir / "a").glob("*.tar.gz")).read_bytes()
        second = next((self.dir / "b").glob("*.tar.gz")).read_bytes()
        self.assertEqual(sha(first), sha(second))
        with tarfile.open(self.dir / "a" / next((self.dir / "a").glob("*.tar.gz")).name) as tar:
            names = tar.getnames()
        self.assertFalse([n for n in names if any(w in n.lower() for w in ("cuda", "tensorrt", "migraphx", "providers"))])
        self.assertTrue(any(n.endswith("cfa4-ai-onnx-worker") for n in names))

    def test_into_adds_the_worker_and_the_runtime_to_a_package_tree_only(self) -> None:
        tree = self.dir / "tree"
        (tree / "usr/bin").mkdir(parents=True)
        (tree / "usr/bin/cfa4-cli").write_text("cli", encoding="utf-8")
        r = subprocess.run(
            ["bash", str(STAGE), "--worker", str(self.worker), "--runtime", str(self.runtime), "--into", str(tree), "--env", str(self.env)],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue((tree / "usr/lib/cfa4/ai/cfa4-ai-onnx-worker").is_file())
        self.assertTrue((tree / f"usr/lib/cfa4/onnxruntime-{VERSION}/lib/libonnxruntime.so.{VERSION}").is_file())
        self.assertEqual((tree / "usr/bin/cfa4-cli").read_text(encoding="utf-8"), "cli")
        self.assertFalse(list(tree.glob("*.tar.gz")) or list(tree.glob("*.deb")))
        sums = (tree / "usr/lib/cfa4/ai/SHA256SUMS").read_text(encoding="utf-8")
        self.assertIn("cfa4-ai-onnx-worker", sums)
        self.assertNotIn("cli", sums.replace("cfa4-ai-onnx-worker", ""))

    def test_an_existing_output_directory_is_refused(self) -> None:
        (self.dir / "exists").mkdir()
        r = self.run_stage("exists")
        self.assertNotEqual(r.returncode, 0)


if __name__ == "__main__":
    unittest.main()
