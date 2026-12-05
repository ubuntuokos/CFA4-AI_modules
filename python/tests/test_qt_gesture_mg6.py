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


class _Engine:
    """Answers every gesture command with ``state``; records what the layer sent."""

    def __init__(self, **state: Any) -> None:
        self.state: dict[str, Any] = {"armed": True, "hudFrame": {"show": False}, **state}
        self.sent: list[tuple[str, dict[str, Any]]] = []

    def execute(self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None) -> int:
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


def _mouse(widget: QtWidgets.QWidget, kind: Any, x: int, y: int, button: Any, buttons: Any, stamp: int = 1) -> QtGui.QMouseEvent:
    """A mouse event at ``(x, y)`` of ``widget``, with its global position filled in."""
    local = QtCore.QPointF(x, y)
    event = QtGui.QMouseEvent(kind, local, QtCore.QPointF(widget.mapToGlobal(local.toPoint())), button, buttons, QtCore.Qt.KeyboardModifier.NoModifier)
    event.setTimestamp(stamp)
    return event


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
    window.close()


def test_a_button_claim_holds_only_over_the_panel_it_was_named_for(app: Any) -> None:
    """S2: ``buttonClaims`` answer the probe sent over one panel; over another panel (another
    context) the right button stays with the GUI."""
    class TimelineClaims(_Engine):
        """The left + right combination is configured for the Timeline only."""

        def execute(self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None) -> int:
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
    window.close()
    # the same claims over the panel they were named for take the right button
    engine = TimelineClaims(probeCodes=[1], buttonClaims=[2])
    window, panel, _child, layer = _setup(app, engine)
    assert layer.eventFilter(panel, _mouse(panel, PRESS, 20, 20, LEFT, LEFT, 23)) is False
    assert layer.eventFilter(panel, _mouse(panel, PRESS, 21, 20, RIGHT, LEFT | RIGHT, 24)) is True
    assert engine.samples()[-1]["claimed"] is True
    window.close()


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
    window.close()
