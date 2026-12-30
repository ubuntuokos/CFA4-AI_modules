"""Validate CFA4 offline packaging policy, never install dependencies."""
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PREFLIGHT = ROOT / "scripts/release/check-cfa4-package-prereqs.sh"
BUILDER = ROOT / "scripts/release/build-cfa4-four-formats.sh"
HOSTED = ROOT / ".github/workflows/cfa4-four-formats-hosted.yml"
CANDIDATE = ROOT / ".github/workflows/cfa4-release-candidate.yml"


class OfflinePackagingTests(unittest.TestCase):
    def test_scripts_have_valid_bash_syntax(self):
        for path in (PREFLIGHT, BUILDER):
            with self.subTest(path=path):
                subprocess.run(["bash", "-n", str(path)], check=True,
                               capture_output=True, text=True)

    def test_reject_unsupported_rpm_without_touching_host(self):
        result = subprocess.run(
            ["bash", str(PREFLIGHT), "--formats", "rpm"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("unsupported CFA4 package format: rpm", result.stderr)

    def test_no_appimage_or_flatpak_tool_is_preflighted(self):
        content = PREFLIGHT.read_text()
        for fragment in ("APPIMAGETOOL", "appimagetool", "flatpak", "CFA4_PYSIDE6_WHEELS"):
            self.assertNotIn(fragment, content)
        for forbidden in ("apt-get", "curl ", "wget "):
            self.assertNotIn(forbidden, content)

    def test_preflight_occurs_before_builder(self):
        content = BUILDER.read_text()
        self.assertLess(content.index('check-cfa4-package-prereqs.sh'),
                        content.index('packaging/linux/package.sh'))



if __name__ == "__main__":
    unittest.main()
