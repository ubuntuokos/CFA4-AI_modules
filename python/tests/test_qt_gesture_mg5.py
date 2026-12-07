"""Qt6 side of MG5 (CFA4-CONTROL-SURFACE-GESTURE-001): the V-19 command list, the combination
editor's wheel, rocker, multi-button and area triggers, the editor pad's engine modifiers, the
window wheel filter and the engine's view zoom commands.

A stub stands in for the engine (as in test_qt_gesture_ui.py); the engine side is covered by the
Rust tests (gesture_ui tests_mg5).
"""

from __future__ import annotations

import os
from pathlib import Path
from typing import TYPE_CHECKING, Any

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
if TYPE_CHECKING:
    from PySide6 import QtCore, QtGui, QtWidgets
else:
    QtCore = pytest.importorskip("PySide6.QtCore", exc_type=ImportError)
    QtGui = pytest.importorskip("PySide6.QtGui", exc_type=ImportError)
    QtWidgets = pytest.importorskip("PySide6.QtWidgets", exc_type=ImportError)

from cfa4_qt.gesture_hud import GestureLayer, engine_modifiers  # noqa: E402
from cfa4_qt.panels.gesture_settings import _rule_allows  # noqa: E402
from cfa4_qt.panels.settings import PreferencesDialog  # noqa: E402

from test_qt_control_surfaces import find  # noqa: E402
from test_qt_gesture_ui import GestureEngine, _state  # noqa: E402

# MG0 decision 6, V-19 option C, 2026-11-29: the engine's ``commandRules``.
RULES: dict[str, Any] = {
    "namespaces": ["playback", "playhead", "window"],
    "targeted": [
        "mediaBrowser.navigate",
        "mediaBrowser.select",
        "mediaBrowser.openInSource",
        "mediaBrowser.favorite",
        "view.zoomIn",
        "view.zoomOut",
        "view.zoomToSequence",
        "audio.toggleScrubbing",
    ],
    "free": ["mediaBrowser.import", "effects.apply", "effects.remove", "timeline.toggleMuteTargetedAudio", "timeline.toggleSoloTargetedAudio"],
}

COMMANDS = [
    ("playback.toggle", "Play/Stop"),
    ("mediaBrowser.favorite", "Favorite"),
    ("mediaBrowser.import", "Import"),
    ("mediaBrowser.settings", "Media Browser Settings"),
    ("audio.toggleScrubbing", "Audio Scrubbing"),
    ("timeline.toggleMuteTargetedAudio", "Mute Targeted Audio"),
    ("edit.undo", "Undo"),
    ("clip.delete", "Delete"),
]


@pytest.fixture(scope="module")
def app() -> Any:
    return QtWidgets.QApplication.instance() or QtWidgets.QApplication([])


def _dialog(engine: GestureEngine) -> PreferencesDialog:
    return PreferencesDialog(None, engine, "controlSurfaces", commands=lambda: list(COMMANDS))


def _offered(dialog: PreferencesDialog, name: str) -> set[str]:
    combo = find(dialog, QtWidgets.QComboBox, name)
    return {str(combo.itemData(i)) for i in range(combo.count())}


def test_the_rules_allow_the_namespaces_and_the_exact_v19_ids_only() -> None:
    for command in ("playback.toggle", "playhead.stepBack", "window.controlSurfaces", *RULES["targeted"], *RULES["free"]):
        assert _rule_allows(RULES, command), command
    for command in ("mediaBrowser.settings", "mediaBrowser", "view.zoomInX", "effects.applyAll", "edit.undo", "clip.delete", "playbackx.toggle"):
        assert not _rule_allows(RULES, command), command
    # Without rules from the engine the MG0 namespaces still hold, and nothing more.
    assert _rule_allows({}, "playback.toggle")
    assert not _rule_allows({}, "mediaBrowser.favorite")


def test_the_command_lists_offer_only_what_a_gesture_may_run(app: Any) -> None:
    engine = GestureEngine()
    engine.gesture = _state(commandRules=RULES)
    dialog = _dialog(engine)
    allowed = {"playback.toggle", "mediaBrowser.favorite", "mediaBrowser.import", "audio.toggleScrubbing", "timeline.toggleMuteTargetedAudio"}
    for name in ("settings.controlSurfaces.gesture.comboCommand", "settings.controlSurfaces.gesture.mapCommand"):
        offered = _offered(dialog, name)
        assert offered == allowed, (name, offered)
        assert not offered & {"mediaBrowser.settings", "edit.undo", "clip.delete"}
    dialog.close()
    dialog.deleteLater()
    QtCore.QCoreApplication.sendPostedEvents(None, QtCore.QEvent.Type.DeferredDelete)


def test_the_combination_editor_sends_wheel_rocker_gesture_and_area(app: Any) -> None:
    engine = GestureEngine()
    engine.gesture = _state(commandRules=RULES)
    dialog = _dialog(engine)
    find(dialog, QtWidgets.QLineEdit, "settings.controlSurfaces.gesture.comboRoles").setText("8")
    trigger = find(dialog, QtWidgets.QComboBox, "settings.controlSurfaces.gesture.comboTrigger")
    assert [trigger.itemData(i) for i in range(trigger.count())] == ["chord", "wheel", "rocker", "gesture", "area"]
    add = find(dialog, QtWidgets.QPushButton, "settings.controlSurfaces.gesture.comboAdd")

    def sent() -> dict[str, Any]:
        return [params for command, params in engine.sent if command == "surface.gesture.combo"][-1]

    trigger.setCurrentIndex(trigger.findData("wheel"))
    wheel = find(dialog, QtWidgets.QComboBox, "settings.controlSurfaces.gesture.comboWheel")
    wheel.setCurrentIndex(wheel.findData("down"))
    find(dialog, QtWidgets.QCheckBox, "settings.controlSurfaces.gesture.comboCtrl").setChecked(True)
    add.click()
    body = sent()
    assert (body["trigger"], body["wheel"], body["modifiers"], body["roles"]) == ("wheel", "down", 1, [8])

    trigger.setCurrentIndex(trigger.findData("rocker"))
    find(dialog, QtWidgets.QCheckBox, "settings.controlSurfaces.gesture.comboRelease").setChecked(True)
    add.click()
    assert (sent()["trigger"], sent()["activation"]) == ("rocker", "release")

    trigger.setCurrentIndex(trigger.findData("gesture"))
    find(dialog, QtWidgets.QLineEdit, "settings.controlSurfaces.gesture.comboGesture").setText("L")
    add.click()
    assert (sent()["trigger"], sent()["gesture"]) == ("gesture", "L")

    trigger.setCurrentIndex(trigger.findData("area"))
    area = find(dialog, QtWidgets.QComboBox, "settings.controlSurfaces.gesture.comboArea")
    area.setCurrentIndex(area.findData("add"))
    add.click()
    assert (sent()["trigger"], sent()["area"]) == ("area", "add")
    assert "command" not in sent()
    dialog.close()
    dialog.deleteLater()
    QtCore.QCoreApplication.sendPostedEvents(None, QtCore.QEvent.Type.DeferredDelete)


def test_the_combination_warnings_are_shown(app: Any) -> None:
    engine = GestureEngine()
    engine.gesture = _state(comboWarnings=[{"key": "8+0", "context": "timeline", "warning": "the timeline's own wheel zoom"}])
    dialog = _dialog(engine)
    label = find(dialog, QtWidgets.QLabel, "settings.controlSurfaces.gesture.comboWarnings")
    assert "8+0 [timeline]: the timeline's own wheel zoom" in label.text()
    dialog.close()
    dialog.deleteLater()
    QtCore.QCoreApplication.sendPostedEvents(None, QtCore.QEvent.Type.DeferredDelete)


def test_the_editor_pad_sends_engine_modifier_bits_and_wheel_steps(app: Any) -> None:
    engine = GestureEngine()
    dialog = _dialog(engine)
    pad = find(dialog, QtWidgets.QWidget, "settings.controlSurfaces.gesture.learnCanvas")
    mods = QtCore.Qt.KeyboardModifier.ControlModifier | QtCore.Qt.KeyboardModifier.AltModifier
    press = QtGui.QMouseEvent(
        QtCore.QEvent.Type.MouseButtonPress, QtCore.QPointF(5, 5), QtCore.QPointF(5, 5), QtCore.Qt.MouseButton.RightButton, QtCore.Qt.MouseButton.RightButton, mods
    )
    QtWidgets.QApplication.sendEvent(pad, press)
    wheel = QtGui.QWheelEvent(
        QtCore.QPointF(5, 5), QtCore.QPointF(5, 5), QtCore.QPoint(0, 0), QtCore.QPoint(0, -120), QtCore.Qt.MouseButton.NoButton, QtCore.Qt.KeyboardModifier.ShiftModifier, QtCore.Qt.ScrollPhase.NoScrollPhase, False
    )
    QtWidgets.QApplication.sendEvent(pad, wheel)
    samples = [params for command, params in engine.sent if command == "surface.gesture.sample"]
    assert samples[-2]["op"] == "press" and samples[-2]["modifiers"] == 1 | 4
    assert samples[-1] == {"op": "wheel", "dx": 0, "dy": -120, "from": "editor", "modifiers": 2}
    assert engine_modifiers(QtCore.Qt.KeyboardModifier.MetaModifier) == 8
    dialog.close()
    dialog.deleteLater()
    QtCore.QCoreApplication.sendPostedEvents(None, QtCore.QEvent.Type.DeferredDelete)


class _WheelEngine:
    def __init__(self, claims: list[int]) -> None:
        self.claims = claims
        self.sent: list[tuple[str, dict[str, Any]]] = []

    def execute(self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None) -> int:
        self.sent.append((command, params or {}))
        if on_reply is not None:
            on_reply({"armed": True, "hudFrame": {"show": False}, "wheelClaims": self.claims}, None)
        return 0


@pytest.mark.parametrize(("claims", "taken"), [([0], True), ([1], False), ([], False)])
def test_the_window_wheel_is_taken_only_while_the_engine_claims_it(app: Any, claims: list[int], taken: bool) -> None:
    """Decisions 1 and 4: with a gesture button held and claimed, the filter takes the wheel step;
    otherwise the panel keeps its own scroll and zoom."""
    window = QtWidgets.QWidget()
    window.resize(320, 200)
    panel = QtWidgets.QWidget(window)
    panel.setGeometry(0, 0, 320, 200)
    engine = _WheelEngine(claims)
    window.show()
    layer = GestureLayer(window, engine)
    app.processEvents()
    side = QtCore.Qt.MouseButton.BackButton
    press = QtGui.QMouseEvent(QtCore.QEvent.Type.MouseButtonPress, QtCore.QPointF(50, 50), QtCore.QPointF(50, 50), side, side, QtCore.Qt.KeyboardModifier.NoModifier)
    layer.eventFilter(panel, press)
    wheel = QtGui.QWheelEvent(
        QtCore.QPointF(50, 50), QtCore.QPointF(50, 50), QtCore.QPoint(0, 0), QtCore.QPoint(0, 120), side, QtCore.Qt.KeyboardModifier.NoModifier, QtCore.Qt.ScrollPhase.NoScrollPhase, False
    )
    assert layer.eventFilter(panel, wheel) is taken
    wheels = [params for command, params in engine.sent if command == "surface.gesture.sample" and params.get("op") == "wheel"]
    assert bool(wheels) is taken
    if taken:
        assert (wheels[-1]["from"], wheels[-1]["dy"], wheels[-1]["modifiers"]) == ("window", 120, 0)
    window.close()
    window.deleteLater()
    QtCore.QCoreApplication.sendPostedEvents(None, QtCore.QEvent.Type.DeferredDelete)


def test_view_zoom_commands_run_in_the_qt_gui(app: Any, tmp_path: Path) -> None:
    """Decision 3: the engine's view.zoomIn / zoomOut / zoomToSequence are Qt actions a gesture can call."""
    import stat

    from cfa4_qt.engine import EngineClient
    from cfa4_qt.main_window import MainWindow

    from test_qt_gui import FAKE_ENGINE, wait_until

    fake = tmp_path / "fake-cfa4-cli"
    fake.write_text(FAKE_ENGINE.lstrip(), encoding="utf-8")
    fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
    settings = QtCore.QSettings(str(tmp_path / "s.ini"), QtCore.QSettings.Format.IniFormat)
    engine = EngineClient(fake)
    win = MainWindow(engine, settings)
    engine.start()
    try:
        canvas = win.timeline.canvas
        for cid in ("view.zoomIn", "view.zoomOut", "view.zoomToSequence"):
            assert wait_until(app, lambda c=cid: c in win.registry.local_actions), cid
        canvas.pps = 100.0
        win.run_surface_action({"command": "view.zoomIn"})
        assert canvas.pps == pytest.approx(125.0)  # the timeline's own + button
        win.run_surface_action({"command": "view.zoomOut"})
        assert canvas.pps == pytest.approx(100.0)
        canvas.pps = 3.0
        win.run_surface_action({"command": "view.zoomToSequence"})
        assert canvas.pps != pytest.approx(3.0)
    finally:
        win._quit_confirmed = True
        win.close()


class _ClaimEngine:
    """Replies as the engine does for a window combination left + right (§2.10 exception)."""

    def __init__(self, probe: list[int], claims: list[int]) -> None:
        self.state = {"armed": True, "hudFrame": {"show": False}, "probeCodes": probe, "buttonClaims": claims}
        self.sent: list[tuple[str, dict[str, Any]]] = []

    def execute(self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None) -> int:
        self.sent.append((command, params or {}))
        if on_reply is not None:
            on_reply(self.state, None)
        return 0


class _Panel(QtWidgets.QWidget):
    def __init__(self, parent: QtWidgets.QWidget) -> None:
        super().__init__(parent)
        self.releases: list[tuple[int, int]] = []

    def mouseReleaseEvent(self, event: QtGui.QMouseEvent) -> None:
        self.releases.append((int(event.position().x()), int(event.position().y())))


def _mouse(kind: Any, x: int, y: int, button: Any, buttons: Any) -> QtGui.QMouseEvent:
    return QtGui.QMouseEvent(kind, QtCore.QPointF(x, y), QtCore.QPointF(x, y), button, buttons, QtCore.Qt.KeyboardModifier.NoModifier)


def test_a_window_left_right_combination_probes_then_takes_the_right_button(app: Any) -> None:
    """Decision 2 (§2.10 deviation): the left press is only a probe and stays with the panel; the
    right press the engine claimed is taken; the panel gets its left release at the last point."""
    window = QtWidgets.QWidget()
    window.resize(320, 200)
    panel = _Panel(window)
    panel.setGeometry(0, 0, 320, 200)
    engine = _ClaimEngine([1], [2])
    window.show()
    layer = GestureLayer(window, engine)
    app.processEvents()
    left, right = QtCore.Qt.MouseButton.LeftButton, QtCore.Qt.MouseButton.RightButton
    press = QtCore.QEvent.Type.MouseButtonPress
    release = QtCore.QEvent.Type.MouseButtonRelease
    assert layer.eventFilter(panel, _mouse(press, 40, 40, left, left)) is False
    samples = [params for command, params in engine.sent if command == "surface.gesture.sample"]
    assert samples[-1]["op"] == "press" and samples[-1]["probe"] is True
    assert layer.eventFilter(panel, _mouse(press, 41, 40, right, left | right)) is True
    samples = [params for command, params in engine.sent if command == "surface.gesture.sample"]
    assert samples[-1]["op"] == "press" and samples[-1]["claimed"] is True and samples[-1]["code"] == 2
    assert layer.eventFilter(panel, _mouse(release, 60, 60, left, right)) is True
    assert len(panel.releases) == 1
    assert layer.eventFilter(panel, _mouse(release, 60, 60, right, QtCore.Qt.MouseButton.NoButton)) is True
    window.close()
    window.deleteLater()
    QtCore.QCoreApplication.sendPostedEvents(None, QtCore.QEvent.Type.DeferredDelete)


def test_without_a_window_combination_the_left_button_stays_on_the_mg4_path(app: Any) -> None:
    window = QtWidgets.QWidget()
    window.resize(320, 200)
    panel = _Panel(window)
    panel.setGeometry(0, 0, 320, 200)
    engine = _ClaimEngine([], [])
    window.show()
    layer = GestureLayer(window, engine)
    app.processEvents()
    left = QtCore.Qt.MouseButton.LeftButton
    assert layer.eventFilter(panel, _mouse(QtCore.QEvent.Type.MouseButtonPress, 40, 40, left, left)) is False
    assert not [params for command, params in engine.sent if params.get("probe")]
    assert layer.eventFilter(panel, _mouse(QtCore.QEvent.Type.MouseButtonRelease, 40, 40, left, QtCore.Qt.MouseButton.NoButton)) is False
    window.close()
    window.deleteLater()
    QtCore.QCoreApplication.sendPostedEvents(None, QtCore.QEvent.Type.DeferredDelete)
