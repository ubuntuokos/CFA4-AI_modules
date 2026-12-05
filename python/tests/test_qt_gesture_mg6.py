"""Qt6 side of MG6 (CFA4-CONTROL-SURFACE-GESTURE-001): stabilisation of the window layer (one
report per mouse event, claims only for their panel, arming picked up on activation), window
coordinates for the samples (D2) and the V-19 audio commands' path (D4).

A stub stands in for the engine; the engine side is in the Rust ``gesture_ui`` MG6 tests.
"""

from __future__ import annotations

import os
from typing import TYPE_CHECKING, Any

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
if TYPE_CHECKING:
    from PySide6 import QtCore, QtGui, QtWidgets
else:
    QtCore = pytest.importorskip("PySide6.QtCore", exc_type=ImportError)
    QtGui = pytest.importorskip("PySide6.QtGui", exc_type=ImportError)
    QtWidgets = pytest.importorskip("PySide6.QtWidgets", exc_type=ImportError)

from cfa4_qt.gesture_hud import GestureLayer  # noqa: E402

PRESS = QtCore.QEvent.Type.MouseButtonPress
RELEASE = QtCore.QEvent.Type.MouseButtonRelease
MOVE = QtCore.QEvent.Type.MouseMove
LEFT = QtCore.Qt.MouseButton.LeftButton
RIGHT = QtCore.Qt.MouseButton.RightButton
SIDE = QtCore.Qt.MouseButton.BackButton
NONE = QtCore.Qt.MouseButton.NoButton


@pytest.fixture(scope="module")
def app() -> Any:
    return QtWidgets.QApplication.instance() or QtWidgets.QApplication([])


def _close(window: QtWidgets.QWidget) -> None:
    """Close and delete the test window now, with its layer, so no event filter of a finished
    test is left on the application for the next one."""
    window.close()
    window.deleteLater()
    QtCore.QCoreApplication.sendPostedEvents(None, QtCore.QEvent.Type.DeferredDelete)


class _Engine:
    """Answers every gesture command with ``state``; records what the layer sent."""

    def __init__(self, **state: Any) -> None:
        self.state: dict[str, Any] = {"armed": True, "hudFrame": {"show": False}, **state}
        self.sent: list[tuple[str, dict[str, Any]]] = []

    def execute(
        self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None
    ) -> int:
        self.sent.append((command, params or {}))
        if on_reply is not None:
            on_reply(self.state, None)
        return 0

    def samples(self) -> list[dict[str, Any]]:
        return [params for command, params in self.sent if command == "surface.gesture.sample"]


def _setup(app: Any, engine: _Engine) -> tuple[QtWidgets.QWidget, QtWidgets.QWidget, QtWidgets.QWidget, GestureLayer]:
    window = QtWidgets.QWidget()
    window.resize(480, 320)
    panel = QtWidgets.QWidget(window)
    panel.setObjectName("timeline.canvas")
    panel.setGeometry(100, 50, 300, 200)
    child = QtWidgets.QWidget(panel)
    child.setGeometry(10, 10, 100, 100)
    window.show()
    layer = GestureLayer(window, engine)
    app.processEvents()
    return window, panel, child, layer


def _mouse(
    widget: QtWidgets.QWidget, kind: Any, x: int, y: int, button: Any, buttons: Any, stamp: int = 1
) -> QtGui.QMouseEvent:
    """A mouse event at ``(x, y)`` of ``widget``, with its global position filled in."""
    local = QtCore.QPointF(x, y)
    event = QtGui.QMouseEvent(
        kind,
        local,
        QtCore.QPointF(widget.mapToGlobal(local.toPoint())),
        button,
        buttons,
        QtCore.Qt.KeyboardModifier.NoModifier,
    )
    event.setTimestamp(stamp)
    return event


def test_samples_and_the_hud_trail_share_the_window_coordinates(app: Any) -> None:
    """D2: a press 10, 10 inside a panel placed at 100, 50 is reported at 110, 60, the
    coordinates the HUD draws in."""
    engine = _Engine()
    window, panel, _child, layer = _setup(app, engine)
    layer.eventFilter(panel, _mouse(panel, PRESS, 10, 10, SIDE, SIDE))
    layer.eventFilter(panel, _mouse(panel, MOVE, 30, 10, NONE, SIDE, 2))
    press, move = engine.samples()[-2:]
    assert (press["op"], press["x"], press["y"]) == ("press", 110, 60)
    assert (move["op"], move["x"], move["y"]) == ("move", 130, 60)
    layer.eventFilter(panel, _mouse(panel, RELEASE, 30, 10, SIDE, NONE, 3))
    _close(window)


def test_one_mouse_event_is_reported_once_however_far_it_propagates(app: Any) -> None:
    """S1: the copy Qt hands to the parent of a widget that ignored the event, and the one the
    window's own filter sees, are not reported again."""
    engine = _Engine()
    window, panel, child, layer = _setup(app, engine)
    press = _mouse(child, PRESS, 5, 5, SIDE, SIDE, 10)
    for target in (child, panel, window):
        layer.eventFilter(target, press)
    assert [body["op"] for body in engine.samples()] == ["press"]
    # a new event (another timestamp) at the same place is reported
    release = _mouse(child, RELEASE, 5, 5, SIDE, NONE, 11)
    for target in (child, panel):
        layer.eventFilter(target, release)
    assert [body["op"] for body in engine.samples()] == ["press", "release"]
    _close(window)


def test_a_button_claim_holds_only_over_the_panel_it_was_named_for(app: Any) -> None:
    """S2: ``buttonClaims`` answer the probe sent over one panel; over another panel (another
    context) the right button stays with the GUI."""

    class TimelineClaims(_Engine):
        """The left + right combination is configured for the Timeline only."""

        def execute(
            self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None
        ) -> int:
            over = (params or {}).get("widget")
            self.state["buttonClaims"] = [2] if over in (None, "timeline.canvas") else []
            return super().execute(command, params, on_reply, on_error)

    engine = TimelineClaims(probeCodes=[1], buttonClaims=[2])
    window, panel, _child, layer = _setup(app, engine)
    other = QtWidgets.QWidget(window)
    other.setObjectName("mediaBrowser.list")
    other.setGeometry(400, 50, 80, 200)  # right next to the timeline
    other.show()
    app.processEvents()
    # the probe is sent over the timeline: its claims are the timeline's
    assert layer.eventFilter(panel, _mouse(panel, PRESS, 299, 20, LEFT, LEFT, 20)) is False
    assert engine.samples()[-1]["probe"] is True
    # two pixels on, over the next panel: within the drag distance, but not the claims' panel
    assert layer.eventFilter(other, _mouse(other, PRESS, 1, 20, RIGHT, LEFT | RIGHT, 21)) is False
    assert not any(body.get("claimed") for body in engine.samples())
    _close(window)
    # the same claims over the panel they were named for take the right button
    engine = TimelineClaims(probeCodes=[1], buttonClaims=[2])
    window, panel, _child, layer = _setup(app, engine)
    assert layer.eventFilter(panel, _mouse(panel, PRESS, 20, 20, LEFT, LEFT, 23)) is False
    assert layer.eventFilter(panel, _mouse(panel, PRESS, 21, 20, RIGHT, LEFT | RIGHT, 24)) is True
    assert engine.samples()[-1]["claimed"] is True
    _close(window)


def test_arming_made_while_the_window_was_inactive_reaches_it(app: Any) -> None:
    """S3 / D5: arming switched on in Preferences reaches the window layer when the window is
    active again, without a restart."""
    engine = _Engine(armed=False)
    window, panel, _child, layer = _setup(app, engine)
    assert layer.eventFilter(panel, _mouse(panel, PRESS, 10, 10, SIDE, SIDE, 30)) is False
    assert not engine.samples()
    engine.state["armed"] = True
    inspects = len([c for c, _p in engine.sent if c == "surface.gesture.inspect"])
    layer.eventFilter(window, QtCore.QEvent(QtCore.QEvent.Type.WindowActivate))
    assert len([c for c, _p in engine.sent if c == "surface.gesture.inspect"]) == inspects + 1
    layer.eventFilter(panel, _mouse(panel, PRESS, 10, 10, SIDE, SIDE, 31))
    assert engine.samples()[-1]["op"] == "press"
    _close(window)


@pytest.mark.parametrize(
    "command", ["audio.toggleScrubbing", "timeline.toggleMuteTargetedAudio", "timeline.toggleSoloTargetedAudio"]
)
def test_the_v19_audio_commands_run_through_the_engine_command_path(app: Any, command: str) -> None:
    """MG6 D4: these three ids are engine commands (``crates/engine/src/keyboard.rs``, run in
    ``keyboard_tests``), listed by ``engine.commands``. A gesture's ``surfaceAction`` reaches
    them through ``run_surface_action`` → ``run_menu_command``, the path their keys and menus
    use, so no second, Qt-only action is made for them."""
    from types import SimpleNamespace
    from typing import cast

    from cfa4_qt.main_window import MainWindow

    ran: list[tuple[str, dict[str, Any]]] = []
    window = SimpleNamespace(
        registry=SimpleNamespace(local_actions={}, commands={command: SimpleNamespace(enabled=True)}),
        run_menu_command=lambda cid, params: ran.append((cid, params)),
        surface_trim=lambda _cid, _params: False,
    )
    MainWindow.run_surface_action(cast(Any, window), {"command": command, "params": {}, "device": "pointer:seat"})
    assert ran == [(command, {})]
    # a disabled command (no sequence for mute / solo) does nothing, as from its key
    window.registry.commands[command].enabled = False
    MainWindow.run_surface_action(cast(Any, window), {"command": command, "params": {}, "device": "pointer:seat"})
    assert ran == [(command, {})]


def test_hud_frame_time_and_accessibility_options(app: Any) -> None:
    """AC-05 (HUD part, synthetic) and AC-17 (HUD options): a 64-point trail frame paints well
    within 16 ms on this machine (offscreen; printed, not a reference-machine measurement), the
    reduced-animation option draws no trail, and high contrast draws it in white."""
    import statistics
    import time

    window = QtWidgets.QWidget()
    window.resize(1280, 720)
    window.show()
    layer = GestureLayer(window, _Engine(armed=False))
    app.processEvents()
    hud = layer.hud
    trail = [[100 + 15 * i, 200] for i in range(64)]
    frame: dict[str, Any] = {"show": True, "trail": trail, "direction": "right", "hint": "playback.toggle"}
    hud.set_frame(frame)
    times: list[float] = []
    for _ in range(200):
        start = time.perf_counter()
        hud.repaint()
        times.append((time.perf_counter() - start) * 1000)
    times.sort()
    p95 = times[int(len(times) * 0.95) - 1]
    print(
        f"MG6 HUD frame (synthetic, offscreen, 1280x720, 64 points, n=200): median {statistics.median(times):.3f} ms, p95 {p95:.3f} ms"
    )
    assert p95 <= 16.0

    def pixel(**options: Any) -> QtGui.QColor:
        hud.set_frame({**frame, **options})
        return hud.grab().toImage().pixelColor(400, 200)

    drawn = pixel()
    assert drawn.alpha() > 0 and drawn.blue() > drawn.red()
    assert pixel(reduced=True).alpha() == 0, "reduced animation draws no trail"
    white = pixel(contrast=True)
    assert (white.red(), white.green(), white.blue()) == (255, 255, 255)
    _close(window)


def test_an_idle_window_sends_nothing(app: Any) -> None:
    """AC-05 (idle part, as far as a test can show it): with no gesture button down the window
    layer sends no sample for pointer moves, keeps no timer of its own and leaves the HUD hidden.
    The 0 extra CPU on the reference machine stays deferred."""
    engine = _Engine()
    window, panel, _child, layer = _setup(app, engine)
    sent = len(engine.sent)
    for step in range(50):
        layer.eventFilter(panel, _mouse(panel, MOVE, 5 + step, 5, NONE, NONE, 100 + step))
    app.processEvents()
    assert len(engine.sent) == sent
    assert not layer.findChildren(QtCore.QTimer)
    assert not layer.hud.isVisible()
    _close(window)


def test_closing_preferences_makes_the_layer_read_the_state_again(app: Any, tmp_path: Any) -> None:
    """S3 (D5): closing Preferences makes the window layer read arming and combinations again,
    also where closing the dialog does not reactivate the window."""
    import stat

    from cfa4_qt.engine import EngineClient
    from cfa4_qt.main_window import MainWindow

    from test_qt_gui import FAKE_ENGINE

    fake = tmp_path / "fake-cfa4-cli"
    fake.write_text(FAKE_ENGINE.lstrip(), encoding="utf-8")
    fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
    settings = QtCore.QSettings(str(tmp_path / "s.ini"), QtCore.QSettings.Format.IniFormat)
    engine = EngineClient(fake)
    win = MainWindow(engine, settings)
    engine.start()
    try:
        reads: list[int] = []
        win.gestures.refresh = lambda: reads.append(1)  # type: ignore[method-assign]
        dialog = win.open_settings("controlSurfaces")
        assert reads == []
        dialog.reject()
        app.processEvents()
        assert reads == [1]
    finally:
        win._quit_confirmed = True
        _close(win)


class _Recorder:
    """Makes a widget class that records the mouse events it is given (and keeps its own
    handling), to show an event the gesture layer left alone reached the widget."""

    @staticmethod
    def of(base: Any) -> Any:
        def record(self: Any, event: QtGui.QMouseEvent, handler: str) -> None:
            self.got.append((event.type(), event.button()))
            getattr(base, handler)(self, event)

        return type(
            f"Recording{base.__name__}",
            (base,),
            {
                "got": None,
                "mousePressEvent": lambda self, e: record(self, e, "mousePressEvent"),
                "mouseReleaseEvent": lambda self, e: record(self, e, "mouseReleaseEvent"),
                "mouseDoubleClickEvent": lambda self, e: record(self, e, "mouseDoubleClickEvent"),
                "mouseMoveEvent": lambda self, e: record(self, e, "mouseMoveEvent"),
            },
        )


def _situation(name: str, panel: QtWidgets.QWidget) -> tuple[Any, Any, Any, Any, Any]:
    """One plan chapter-16 / AC-04 situation: (widget, event kind, button, modifiers, cleanup)."""
    W = QtWidgets
    ctrl = QtCore.Qt.KeyboardModifier.ControlModifier
    no = QtCore.Qt.KeyboardModifier.NoModifier
    dbl = QtCore.QEvent.Type.MouseButtonDblClick
    middle = QtCore.Qt.MouseButton.MiddleButton
    cleanup: Any = None
    if name == "right button (context menu, V-12)":
        widget, kind, button, mods = _Recorder.of(W.QWidget)(panel), PRESS, RIGHT, no
    elif name == "middle button (V-13)":
        widget, kind, button, mods = _Recorder.of(W.QWidget)(panel), PRESS, middle, no
    elif name == "double-click":
        widget, kind, button, mods = _Recorder.of(W.QWidget)(panel), dbl, SIDE, no
    elif name == "text field":
        widget, kind, button, mods = _Recorder.of(W.QLineEdit)(panel), PRESS, SIDE, no
    elif name == "scrollbar":
        widget, kind, button, mods = _Recorder.of(W.QScrollBar)(panel), PRESS, SIDE, no
    elif name == "splitter handle":
        splitter = W.QSplitter(panel)
        widget = _Recorder.of(W.QSplitterHandle)(QtCore.Qt.Orientation.Horizontal, splitter)
        kind, button, mods = PRESS, SIDE, no
    elif name == "modal dialog":
        dialog = W.QDialog(panel.window())
        dialog.setModal(True)
        dialog.show()
        widget, kind, button, mods = _Recorder.of(W.QWidget)(dialog), PRESS, SIDE, no
        cleanup = dialog.reject
    else:  # modifier held
        widget, kind, button, mods = _Recorder.of(W.QWidget)(panel), PRESS, SIDE, ctrl
    widget.got = []
    widget.setGeometry(5, 5, 60, 30)
    widget.show()
    return widget, kind, button, mods, cleanup


SITUATIONS = [
    "right button (context menu, V-12)",
    "middle button (V-13)",
    "double-click",
    "text field",
    "scrollbar",
    "splitter handle",
    "modal dialog",
    "modifier held",
]


@pytest.mark.parametrize("name", SITUATIONS)
def test_each_conflict_situation_blocks_the_gesture_and_keeps_the_widget(app: Any, name: str) -> None:
    """AC-04 on the Qt path, one plan chapter-16 situation per case: the sample is marked as a
    conflict (the engine then starts no gesture, see the Rust ``gesture_ui`` tests), the layer
    does not consume the event, and the widget itself receives it."""
    engine = _Engine()
    window, panel, _child, _layer = _setup(app, engine)
    widget, kind, button, mods, cleanup = _situation(name, panel)
    app.processEvents()
    local = QtCore.QPointF(10, 10)
    buttons = button if kind != RELEASE else NONE
    event = QtGui.QMouseEvent(kind, local, QtCore.QPointF(widget.mapToGlobal(local.toPoint())), button, buttons, mods)
    event.setTimestamp(100 + SITUATIONS.index(name))
    QtWidgets.QApplication.sendEvent(widget, event)
    sample = engine.samples()[-1]
    assert sample["conflict"] is True, name
    assert sample["op"] in ("press", "cancel")
    assert not sample.get("claimed")
    assert (kind, button) in widget.got, f"{name}: the widget did not get its event"
    if cleanup is not None:
        cleanup()
    _close(window)


def test_normal_clicks_double_clicks_moves_and_wheel_stay_with_the_widget(app: Any) -> None:
    """AC-04 / V-12: with gestures armed, a plain left click, a left double-click, moves with no
    button and the wheel reach the panel unchanged; the layer reports nothing for them except
    the double-click, which it reports only as a cancel marked as a conflict."""
    engine = _Engine()
    window, panel, _child, _layer = _setup(app, engine)
    widget = _Recorder.of(QtWidgets.QWidget)(panel)
    widget.got = []
    widget.setGeometry(150, 20, 100, 100)
    widget.show()
    app.processEvents()
    before = len(engine.samples())
    send = QtWidgets.QApplication.sendEvent
    stamp = 200
    for kind, button, buttons in (
        (PRESS, LEFT, LEFT),
        (RELEASE, LEFT, NONE),
        (QtCore.QEvent.Type.MouseButtonDblClick, LEFT, LEFT),
        (RELEASE, LEFT, NONE),
        (MOVE, NONE, NONE),
    ):
        stamp += 1
        send(widget, _mouse(widget, kind, 20 + stamp % 7, 20, button, buttons, stamp))
    kinds = [kind for kind, _b in widget.got]
    # QWidget's own double-click handler also calls its press handler, so it is recorded twice
    kinds = [kind for i, kind in enumerate(kinds) if i == 0 or kind != kinds[i - 1]]
    assert kinds == [PRESS, RELEASE, QtCore.QEvent.Type.MouseButtonDblClick, RELEASE]
    # a widget without mouse tracking is not sent plain moves by Qt either; the layer sent nothing for it
    reported = engine.samples()[before:]
    assert [body["op"] for body in reported] == ["cancel"]
    assert reported[0]["conflict"] is True
    wheel = QtGui.QWheelEvent(
        QtCore.QPointF(20, 20),
        QtCore.QPointF(widget.mapToGlobal(QtCore.QPoint(20, 20))),
        QtCore.QPoint(),
        QtCore.QPoint(0, 120),
        NONE,
        QtCore.Qt.KeyboardModifier.NoModifier,
        QtCore.Qt.ScrollPhase.NoScrollPhase,
        False,
    )
    send(widget, wheel)
    assert not any(body.get("op") == "wheel" for body in engine.samples())
    _close(window)


def test_focus_loss_ends_the_stroke_and_the_claimed_state(app: Any) -> None:
    """Device disconnect / focus loss on the Qt path: when the window loses focus during a
    stroke whose right button the engine claimed (§2.10 combination), the layer tells the
    engine ("focus"), forgets the held buttons and the claim, and the next events go to the
    panel again instead of being taken."""
    engine = _Engine(probeCodes=[1], buttonClaims=[2])
    window, panel, _child, layer = _setup(app, engine)
    assert layer.eventFilter(panel, _mouse(panel, PRESS, 20, 20, LEFT, LEFT, 300)) is False
    assert layer.eventFilter(panel, _mouse(panel, PRESS, 21, 20, RIGHT, LEFT | RIGHT, 301)) is True
    assert layer.eventFilter(panel, _mouse(panel, MOVE, 40, 20, NONE, LEFT | RIGHT, 302)) is True
    layer.eventFilter(window, QtCore.QEvent(QtCore.QEvent.Type.WindowDeactivate))
    assert engine.sent[-1][1]["op"] == "focus"
    sent = len(engine.samples())
    # the release that arrives after the focus loss is the panel's, not the layer's
    assert layer.eventFilter(panel, _mouse(panel, RELEASE, 40, 20, RIGHT, LEFT, 303)) is False
    assert layer.eventFilter(panel, _mouse(panel, MOVE, 50, 20, NONE, LEFT, 304)) is False
    assert layer.eventFilter(panel, _mouse(panel, RELEASE, 50, 20, LEFT, NONE, 305)) is False
    assert all(body["op"] != "move" for body in engine.samples()[sent:])
    _close(window)
