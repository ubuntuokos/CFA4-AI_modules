"""MG6 (CFA4-CONTROL-SURFACE-GESTURE-001) Wayland validation, as far as a CI machine can go: the
gesture layer on a real display server, Wayland (weston's headless backend, the ``wayland``
platform) and X11 (Xvfb, the ``xcb`` platform), next to Qt's ``offscreen`` platform.

Each case runs a small Qt program in its own process against its display server. The program
shows a window with a ``timeline.canvas`` panel, puts the gesture layer on it with a stub engine,
and drives a side-button stroke through ``QTest`` (synthetic events through Qt's window-system
interface, not a real mouse). It reports the samples the layer sent, whether the HUD drew, and
the HUD's frame time. A case skips when its display server or PySide6's platform plugin is
missing, and fails instead under ``CFA4_REQUIRE_DISPLAY_SERVERS=1``.

This is not the plan's AC-06 manual record on KDE Plasma on the reference machine, which stays
deferred (``docs/development/deferred-physical-tests.md``); the frame times are synthetic.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import textwrap
from typing import Any

from test_qt_display_servers import ROOT, _plugin_loads, _skip, _wayland, _x11

PROGRAM = textwrap.dedent(
    r"""
    import json, statistics, sys, time
    from PySide6.QtCore import QPoint, Qt
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication, QWidget
    from cfa4_qt.gesture_hud import GestureLayer

    app = QApplication([])


    class Engine:
        def __init__(self):
            self.sent = []

        def execute(self, command, params=None, on_reply=None, on_error=None):
            self.sent.append((command, params or {}))
            if on_reply is not None:
                trail = [[p.get("x"), p.get("y")] for c, p in self.sent if c == "surface.gesture.sample" and "x" in p]
                on_reply({"armed": True, "hudFrame": {"show": bool(trail), "trail": trail[-64:], "direction": "right", "hint": "playback.toggle"}}, None)
            return 0


    window = QWidget()
    window.resize(640, 400)
    panel = QWidget(window)
    panel.setObjectName("timeline.canvas")
    panel.setGeometry(120, 80, 400, 240)
    engine = Engine()
    layer = GestureLayer(window, engine)
    window.show()
    exposed = QTest.qWaitForWindowExposed(window, 10000)
    app.processEvents()
    side = Qt.MouseButton.BackButton
    QTest.mousePress(panel, side, Qt.KeyboardModifier.NoModifier, QPoint(10, 20))
    for step in range(1, 9):
        QTest.mouseMove(panel, QPoint(10 + 15 * step, 20))
    QTest.mouseRelease(panel, side, Qt.KeyboardModifier.NoModifier, QPoint(130, 20))
    app.processEvents()
    samples = [p for c, p in engine.sent if c == "surface.gesture.sample"]
    hud = layer.hud
    hud.set_frame({"show": True, "trail": [[20 + 8 * i, 200 + (i % 7) * 5] for i in range(64)], "direction": "right", "hint": "playback.toggle"})
    times = []
    for _ in range(200):
        start = time.perf_counter()
        hud.repaint()
        times.append((time.perf_counter() - start) * 1000)
    times.sort()
    image = hud.grab()
    print(json.dumps({
        "platform": app.platformName(),
        "exposed": bool(exposed),
        "samples": samples,
        "hudVisible": hud.isVisible(),
        "hudImage": [image.width(), image.height()],
        "medianMs": statistics.median(times),
        "p95Ms": times[int(len(times) * 0.95) - 1],
    }))
    window.close()
    """
)


def _run(platform: str, env: dict[str, str]) -> dict[str, Any]:
    env = {**env, "QT_QPA_PLATFORM": platform, "PYTHONPATH": str(ROOT / "python")}
    if not _plugin_loads(platform, env):
        _skip(f"PySide6's {platform} platform plugin does not load here (its system libraries are missing)")
    run = subprocess.run(
        [sys.executable, "-c", PROGRAM], env=env, cwd=ROOT, capture_output=True, text=True, timeout=120, check=False
    )
    assert run.returncode == 0, run.stderr
    line = [row for row in run.stdout.splitlines() if row.startswith("{")][-1]
    result: dict[str, Any] = json.loads(line)
    return result


def _check(result: dict[str, Any], platform: str) -> None:
    assert result["platform"] == platform
    assert result["exposed"] is True
    ops = [sample["op"] for sample in result["samples"]]
    assert ops[0] == "press" and ops[-1] == "release" and ops.count("press") == 1 and ops.count("release") == 1, ops
    press, release = result["samples"][0], result["samples"][-1]
    # window coordinates (MG6 D2): the panel sits at 120, 80 in the window
    assert (press["x"], press["y"], press["code"]) == (130, 100, 8), press
    assert (release["x"], release["y"]) == (250, 100), release
    assert all(sample["from"] == "window" and sample["widget"] == "timeline.canvas" for sample in result["samples"])
    assert result["hudVisible"] is True
    assert result["hudImage"] == [640, 400]
    # AC-05's HUD bound, as a synthetic guard on this machine; the reference machine is deferred
    assert result["p95Ms"] <= 16.0, result
    print(
        f"MG6 HUD frame on {platform} (synthetic, 640x400, 64 points, n=200): median {result['medianMs']:.3f} ms, p95 {result['p95Ms']:.3f} ms"
    )


def test_the_gesture_layer_on_x11() -> None:
    with _x11() as env:
        _check(_run("xcb", env), "xcb")


def test_the_gesture_layer_on_wayland() -> None:
    with _wayland() as env:
        _check(_run("wayland", env), "wayland")


def test_the_gesture_layer_offscreen() -> None:
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
    _check(_run("offscreen", env), "offscreen")
