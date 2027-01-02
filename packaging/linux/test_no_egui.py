#!/usr/bin/env python3
"""No CFA4 package carries or starts the egui editor (owner decisions 2026-11-12 and 2026-11-14,
https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-QT6-FINISH-001.md Q4.3).

Static checks of the packaging sources; the installer and the package audits exercise the
same rule at run time (test_install.py, scripts/release/test_four_formats.py).
"""

import re
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
APP_ID = "io.github.ubuntuokos.cfa4"


class NoEguiInPackagesTests(unittest.TestCase):
    def test_package_build_compiles_only_the_engine(self):
        script = (HERE / "package.sh").read_text()
        builds = re.findall(r"cargo build [^\n]*", script)
        self.assertTrue(builds)
        for build in builds:
            # the engine, the headless ONNX worker or the converter's launcher (no GUI crate either way)
            self.assertRegex(build, r"-p (cfa4-cli|cfa4-ai-onnx-worker|cfa4-sandbox --bin cfa4-(convert|skillscan)-launch)\b")
            self.assertNotRegex(build, r"-p cfa4(\s|$)", build)
            self.assertNotIn("cfa4/", build.replace("cfa4-cli/", ""), build)
        self.assertNotIn('"$BIN/cfa4"', script)
        # the familiar `cfa4` command is the Qt GUI's launcher
        self.assertIn('install -Dm755 "$HERE/cfa4-qt" "$STAGE/usr/bin/cfa4"', script)

    def test_menu_entries_start_the_qt_gui(self):
        for name in (f"{APP_ID}.desktop", f"{APP_ID}.credits.desktop"):
            entry = (HERE / name).read_text()
            self.assertRegex(entry, r"(?m)^Exec=cfa4-qt ", name)
            self.assertRegex(entry, r"(?m)^TryExec=cfa4-qt$", name)

    def test_installer_has_no_egui_branch(self):
        script = (HERE / "install.sh").read_text()
        self.assertNotIn("gui=cfa4\n", script)
        self.assertNotIn("keeps egui", script)
        self.assertIn('Exec=*) printf \'Exec="%s" %%F\\n\' "$exec_path"', script)
        self.assertIn('printf \'%s\' "$prefix/bin/cfa4-qt"', script)

if __name__ == "__main__":
    unittest.main()
