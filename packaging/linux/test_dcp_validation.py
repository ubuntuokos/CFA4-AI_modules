#!/usr/bin/env python3
"""The Linux packages and DCP validation (plan DCP-18, https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/DCP-VALIDATION-2026-10-27.md §7.3).

Static checks of the packaging sources: every package method ships the engine that serves the
`dcp.*` commands, none bundles Ruby or the optional dcp_inspect reference engine, none installs
gems globally.
"""

import re
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
APP_ID = "io.github.ubuntuokos.cfa4"
SOURCES = ("package.sh", "nfpm.yaml", "install.sh", "postinst.sh")


def sources():
    for name in SOURCES:
        yield name, (HERE / name).read_text()


class DcpValidationPackagingTests(unittest.TestCase):
    def test_engine_with_dcp_commands_is_in_every_package(self):
        self.assertIn('install -Dm755 "$BIN/cfa4-cli" "$STAGE/usr/bin/cfa4-cli"', (HERE / "package.sh").read_text())
        self.assertIn("dst: /usr/bin/cfa4-cli", (HERE / "nfpm.yaml").read_text())

    def test_no_package_bundles_ruby_or_the_reference_engine(self):
        for name, text in sources():
            self.assertNotRegex(text, r"(?i)\bruby\b|\bgem install\b|nokogiri|dcp_inspect|dcp-inspect", name)

    def test_no_package_writes_global_gems(self):
        for name, text in sources():
            self.assertNotRegex(text, r"(?i)\bgem\s+(install|update)\b|GEM_HOME|GEM_PATH", name)

if __name__ == "__main__":
    unittest.main()
