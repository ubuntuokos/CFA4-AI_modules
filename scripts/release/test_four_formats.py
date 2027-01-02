"""Offline, synthetic artifact tests. Not a substitute for real package builds."""
from __future__ import annotations

import hashlib
import re
import sys
import tarfile
import tempfile
import unittest
from io import BytesIO
from pathlib import Path
from unittest.mock import patch

RELEASE_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(RELEASE_DIR))
import verify_cfa4_packages as audit

VERSION = "0.10.0"
ROOT_NAME = f"cfa4-{VERSION}-linux-x86_64"
DOC = "share/doc/cfa4"


def doc_entries(base: str) -> dict[str, bytes]:
    return {f"{base}/{name}": b"licence text" for name in audit.package_docs()}


class FourFormatArtifactTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="cfa4-four-formats-")
        self.addCleanup(self.tmp.cleanup)
        self.dist = Path(self.tmp.name)
        self.names = audit.expected_names(VERSION)
        for name in self.names:
            path = self.dist / name
            if name.endswith(".deb"):
                path.write_bytes(b"!<arch>\nfixture")
            else:
                self.make_tar(path)
        self.write_sums()

    def make_tar(self, path, *, remove=(), wrong_version=False, unsafe=False, extra=(), egui=False):
        entries = {
            "install.sh": b"#!/bin/sh\n",
            # Q4.3: `cfa4` is a copy of the Qt GUI's launcher, unless the test plants the egui editor
            "bin/cfa4": b"\x7fELF native egui editor" if egui else b"#!/usr/bin/python3\nqt launcher\n",
            "bin/cfa4-cli": b"native cli",
            "bin/cfa4-convert-launch": b"native launcher",
            "bin/cfa4-skillscan-launch": b"native launcher",
            "bin/cfa4-qt": b"#!/usr/bin/python3\nqt launcher\n",
            f"share/applications/{audit.APP_ID}.desktop":
                f"[Desktop Entry]\nName=CFA4\nIcon={audit.APP_ID}\n".encode(),
            f"share/mime/packages/{audit.APP_ID}.xml": b"<mime-info/>",
            f"share/metainfo/{audit.APP_ID}.metainfo.xml":
                (f"<component><id>{audit.APP_ID}</id><releases><release "
                 f"version=\"{'0.9.9' if wrong_version else VERSION}\"/></releases>"
                 f"</component>").encode(),
            f"share/icons/hicolor/scalable/apps/{audit.APP_ID}.svg": b"<svg/>",
            f"{audit.FFMPEG_DIR}/lib/libavcodec.so.62": b"\x7fELF fixture",
            f"{audit.FFMPEG_DIR}/lib/libavformat.so.62": b"\x7fELF fixture",
            f"{audit.FFMPEG_DIR}/lib/libavutil.so.60": b"\x7fELF fixture",
            f"{audit.FFMPEG_DIR}/lib/libdav1d.so.7": b"\x7fELF fixture",
            f"{audit.FFMPEG_DIR}/share/doc/ffmpeg/BUILDINFO": f"FFmpeg {audit.FFMPEG_VERSION}".encode(),
            f"{audit.FFMPEG_DIR}/share/doc/ffmpeg/COPYING.GPLv3": b"GPL",
            f"{audit.FFMPEG_DIR}/share/doc/ffmpeg/LICENSE.md": b"licence",
            f"{audit.FFMPEG_DIR}/share/doc/ffmpeg/AMF-LICENSE.txt": b"MIT",
            **doc_entries(DOC),
            **{name: b"skill fixture" for name in audit.SKILL_FILES},
            **{name: b"fixture" for name in extra},
        }
        with tarfile.open(path, "w:gz") as archive:
            for filename, content in entries.items():
                if filename in remove:
                    continue
                info = tarfile.TarInfo(f"{ROOT_NAME}/{filename}")
                info.mode = 0o755 if filename in ("install.sh", "bin/cfa4", "bin/cfa4-cli", "bin/cfa4-convert-launch", "bin/cfa4-skillscan-launch", "bin/cfa4-qt") else 0o644
                info.size = len(content)
                archive.addfile(info, BytesIO(content))
            if unsafe:
                data = b"unsafe"
                bad = tarfile.TarInfo(f"{ROOT_NAME}/../evil")
                bad.size = len(data)
                archive.addfile(bad, BytesIO(data))

    def write_sums(self):
        lines = []
        for name in self.names:
            sha = hashlib.sha256((self.dist / name).read_bytes()).hexdigest()
            lines.append(f"{sha}  {name}")
        (self.dist / "SHA256SUMS").write_text("\n".join(lines) + "\n")

    def test_package_structure_is_checked_without_install(self):
        with patch.object(audit, "verify_deb") as fake_deb:
            report = audit.verify_package_set(self.dist, VERSION)
        self.assertEqual(report["status"], "PASS_PACKAGE_STRUCTURE_NOT_RUNTIME")
        self.assertEqual(len(report["files"]), 2)
        fake_deb.assert_called_once()

    def test_package_docs_match_the_shell_check(self):
        script = (RELEASE_DIR.parents[1] / "scripts/ci/check-package-docs.sh").read_text()
        for name in audit.package_docs():
            if not name.startswith("OFL-"):
                self.assertIn(name, script)

    def test_reject_tarball_without_licence_file(self):
        path = self.dist / self.names[1]
        self.make_tar(path, remove={f"{DOC}/THIRD-PARTY-LICENSES.txt"})
        with self.assertRaisesRegex(audit.AuditError, "THIRD-PARTY-LICENSES.txt"):
            audit.verify_tarball(path, VERSION)

    def test_deb_listing_needs_licence_files(self):
        def listing(skip=(), cfa4_size=9):
            files = {
                "usr/bin/cfa4": cfa4_size, "usr/bin/cfa4-cli": 9, "usr/bin/cfa4-convert-launch": 9, "usr/bin/cfa4-skillscan-launch": 9, "usr/bin/cfa4-qt": 9,
                "usr/lib/udev/rules.d/70-cfa4-surfaces.rules": 9,
                "usr/lib/cfa4/python/cfa4_qt/__main__.py": 9,
                f"usr/share/applications/{audit.APP_ID}.desktop": 9,
                f"usr/share/mime/packages/{audit.APP_ID}.xml": 9,
                f"usr/share/metainfo/{audit.APP_ID}.metainfo.xml": 9,
                f"usr/share/icons/hicolor/scalable/apps/{audit.APP_ID}.svg": 9,
                f"{audit.FFMPEG_DEB_DIR}/lib/libavcodec.so.62": 9,
                f"{audit.FFMPEG_DEB_DIR}/lib/libavformat.so.62": 9,
                f"{audit.FFMPEG_DEB_DIR}/lib/libavutil.so.60": 9,
                **{f"{audit.FFMPEG_DEB_DIR}/{doc}": 9 for doc in audit.FFMPEG_DOCS},
                **{f"usr/{DOC}/{doc}": 9 for doc in audit.package_docs()},
                **{f"usr/{name}": 9 for name in audit.SKILL_FILES},
            }
            lines = ["drwxr-xr-x root/root 0 2026-11-10 12:00 ./usr/"]
            lines += [f"-rw-r--r-- root/root {size} 2026-11-10 12:00 ./{name}"
                      for name, size in files.items() if name not in skip]
            lines.append(f"lrwxrwxrwx root/root 0 2026-11-10 12:00 ./{audit.FFMPEG_DEB_DIR}"
                         "/lib/libavcodec.so -> libavcodec.so.62")
            return "\n".join(lines)

        def fake_dpkg(contents):
            def run(args, **_):
                if args[1] == "--contents":
                    return contents
                return {"Package": "cfa4", "Architecture": "amd64", "Version": f"{VERSION}-1",
                        "Depends": "libgstreamer1.0-0"}[args[3]]
            return run

        deb = self.dist / self.names[0]
        with patch.object(audit.subprocess, "check_output", side_effect=fake_dpkg(listing())):
            audit.verify_deb(deb, VERSION)
        with (
            patch.object(audit.subprocess, "check_output", side_effect=fake_dpkg(listing({f"usr/{DOC}/copyright"}))),
            self.assertRaisesRegex(audit.AuditError, "licence/attribution.*copyright"),
        ):
            audit.verify_deb(deb, VERSION)
        with (
            patch.object(audit.subprocess, "check_output", side_effect=fake_dpkg(listing({"usr/bin/cfa4-qt"}))),
            self.assertRaisesRegex(audit.AuditError, "missing ./usr/bin/cfa4-qt"),
        ):
            audit.verify_deb(deb, VERSION)
        # Q4.3: a `cfa4` that is not the Qt launcher (the egui editor, megabytes) is refused
        with (
            patch.object(audit.subprocess, "check_output", side_effect=fake_dpkg(listing(cfa4_size=48_000_000))),
            self.assertRaisesRegex(audit.AuditError, "not the Qt GUI launcher"),
        ):
            audit.verify_deb(deb, VERSION)

    def test_listing_rejects_entries_outside_the_package(self):
        with self.assertRaisesRegex(audit.AuditError, "unexpected package entry"):
            audit.parse_listing("-rw-r--r-- root/root 1 2026-11-10 12:00 /etc/passwd", "./")
        with self.assertRaisesRegex(audit.AuditError, "unsafe"):
            audit.parse_listing("-rw-r--r-- root/root 1 2026-11-10 12:00 ./usr/../../x", "./")

    def test_reject_modified_bytes(self):
        (self.dist / self.names[1]).write_bytes(b"changed")
        with self.assertRaisesRegex(audit.AuditError, "SHA256 mismatch"):
            audit.verify_checksums(self.dist, self.names)

    def test_reject_wrong_artifact_name(self):
        old = self.names[0]
        (self.dist / "SHA256SUMS").write_text(
            (self.dist / "SHA256SUMS").read_text().replace(old, "../fake.deb")
        )
        with self.assertRaisesRegex(audit.AuditError, "invalid SHA256SUMS entry"):
            audit.verify_checksums(self.dist, self.names)

    def test_reject_missing_tarball_component(self):
        path = self.dist / self.names[1]
        self.make_tar(path, remove={"bin/cfa4-cli"})
        with self.assertRaisesRegex(audit.AuditError, "missing required entries"):
            audit.verify_tarball(path, VERSION)

    def test_tarball_skill_files_are_required_and_the_set_is_closed(self):
        path = self.dist / self.names[1]
        for missing in ("share/cfa4/skills/policy/skillqa-policy.toml", "lib/cfa4/skills/install-scanner",
                        "share/doc/cfa4/skillspector/LICENSE"):
            with self.subTest(missing=missing):
                self.make_tar(path, remove={missing})
                with self.assertRaisesRegex(audit.AuditError, "lacks the skill-QA files"):
                    audit.verify_tarball(path, VERSION)
        for extra, message in (
            (f"{audit.SKILL_PY}/cfa4_devtools/sbom.py", "developer tools beyond skillqa"),
            ("share/cfa4/skills/some/SKILL.md", "skill content"),
            ("share/cfa4/models/weights.gguf", "model file"),
            ("share/cfa4/tools/skillspector/2.13.7/venv/bin/skillspector", "scanner runtime"),
        ):
            with self.subTest(extra=extra):
                self.make_tar(path, extra={extra})
                with self.assertRaisesRegex(audit.AuditError, message):
                    audit.verify_tarball(path, VERSION)
        self.make_tar(path)
        audit.verify_tarball(path, VERSION)

    def test_reject_tarball_carrying_the_egui_editor(self):
        """Q4.3 (owner 2026-11-12, 2026-11-14): bin/cfa4 must be the Qt GUI's launcher."""
        path = self.dist / self.names[1]
        self.make_tar(path, egui=True)
        with self.assertRaisesRegex(audit.AuditError, "not the Qt GUI launcher"):
            audit.verify_tarball(path, VERSION)
        self.make_tar(path, remove={"bin/cfa4-qt"})
        with self.assertRaisesRegex(audit.AuditError, "missing required entries.*cfa4-qt"):
            audit.verify_tarball(path, VERSION)

    def test_reject_tarball_version_drift(self):
        path = self.dist / self.names[1]
        self.make_tar(path, wrong_version=True)
        with self.assertRaisesRegex(audit.AuditError, "AppStream version"):
            audit.verify_tarball(path, VERSION)

    def test_reject_path_traversal_in_tarball(self):
        path = self.dist / self.names[1]
        self.make_tar(path, unsafe=True)
        with self.assertRaisesRegex(audit.AuditError, "unsafe"):
            audit.verify_tarball(path, VERSION)

    def test_reject_tarball_without_ffmpeg(self):
        path = self.dist / self.names[1]
        self.make_tar(path, remove={f"{audit.FFMPEG_DIR}/lib/libavcodec.so.62"})
        with self.assertRaisesRegex(audit.AuditError, f"lacks FFmpeg {re.escape(audit.FFMPEG_VERSION)} lib/libavcodec"):
            audit.verify_tarball(path, VERSION)

    def test_reject_tarball_without_ffmpeg_licence(self):
        path = self.dist / self.names[1]
        self.make_tar(path, remove={f"{audit.FFMPEG_DIR}/share/doc/ffmpeg/BUILDINFO"})
        with self.assertRaisesRegex(audit.AuditError, "licence/source file"):
            audit.verify_tarball(path, VERSION)

    def test_reject_patent_restricted_codec_in_base_tarball(self):
        path = self.dist / self.names[1]
        self.make_tar(path, extra={f"{audit.FFMPEG_DIR}/lib/libx264.so.164"})
        with self.assertRaisesRegex(audit.AuditError, "patent-restricted"):
            audit.verify_tarball(path, VERSION)

    def test_ffmpeg_check_accepts_deb_layout(self):
        names = {f"{audit.FFMPEG_DEB_DIR}/{n}" for n in (
            "lib/libavcodec.so.62", "lib/libavformat.so.62", "lib/libavutil.so.60", *audit.FFMPEG_DOCS)}
        audit.verify_ffmpeg(names, audit.FFMPEG_DEB_DIR, ".deb")
        with self.assertRaisesRegex(audit.AuditError, "patent-restricted"):
            audit.verify_ffmpeg(names | {f"{audit.FFMPEG_DEB_DIR}-restricted/lib/libavcodec.so.62"},
                                audit.FFMPEG_DEB_DIR, ".deb")

    def test_reject_non_deb_magic(self):
        (self.dist / self.names[0]).write_bytes(b"WRONG")
        with self.assertRaisesRegex(audit.AuditError, "invalid .deb"):
            audit.verify_deb(self.dist / self.names[0], VERSION)


if __name__ == "__main__":
    unittest.main()
