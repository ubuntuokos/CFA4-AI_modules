"""Mouse-gesture HUD (CFA4-CONTROL-SURFACE-GESTURE-001, MG3).

The overlay sits inside the CFA4 window and does not take mouse events. It draws what
``surface.gesture.sample`` already decided. Recognition stays in the engine.

MG5: the layer reports wheel steps while a gesture button is held, the object under the
pointer when a stroke starts (a Media Browser file or a Timeline clip), and applies an area
selection the engine hands back to the Media Browser's own selection model.
"""

from __future__ import annotations

import time
from typing import Any

from PySide6.QtCore import QEvent, QItemSelection, QItemSelectionModel, QObject, QPoint, QPointF, QRect, Qt
from PySide6.QtGui import QColor, QMouseEvent, QPainter, QPen, QWheelEvent
from PySide6.QtWidgets import (
    QAbstractItemView,
    QAbstractSpinBox,
    QApplication,
    QDialog,
    QLineEdit,
    QMenu,
    QPlainTextEdit,
    QScrollBar,
    QSplitterHandle,
    QTextEdit,
    QWidget,
)

from .i18n import tr


def qt_int(value: object) -> int:
    number = getattr(value, "value", None)
    return number if isinstance(number, int) else 0


# The engine's modifier bits (cfa4_surface_model::gesture::MOD_*). Qt's flags do not fit a u8.
_MODIFIER_BITS = (
    (Qt.KeyboardModifier.ControlModifier, 1),
    (Qt.KeyboardModifier.ShiftModifier, 2),
    (Qt.KeyboardModifier.AltModifier, 4),
    (Qt.KeyboardModifier.MetaModifier, 8),
)
# MG5 area selection: the Media Browser views only (plan §13). The VFX catalog, the Effect
# library and the Project list come later.
_AREA_VIEWS = ("mediaBrowser.list", "mediaBrowser.thumbnails")
_PATH_ROLE = qt_int(Qt.ItemDataRole.UserRole)
_ENTRY_ROLE = _PATH_ROLE + 1


def engine_modifiers(modifiers: object) -> int:
    flags = qt_int(modifiers)
    bits = 0
    for flag, bit in _MODIFIER_BITS:
        if flags & qt_int(flag):
            bits |= bit
    return bits


class GestureHud(QWidget):
    """An in-window layer. Mouse events pass through it."""

    def __init__(self, parent: QWidget) -> None:
        super().__init__(parent)
        self.setObjectName("gesture.hud")
        self.setAttribute(Qt.WidgetAttribute.WA_TransparentForMouseEvents, True)
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self._frame: dict[str, Any] = {}
        self.hide()

    def set_frame(self, frame: dict[str, Any] | None) -> None:
        self._frame = frame or {}
        show = bool(self._frame.get("show"))
        self.setVisible(show)
        parent = self.parentWidget()
        if show and parent is not None:
            self.setGeometry(parent.rect())
            self.raise_()
        self.update()

    def paintEvent(self, _event: QEvent) -> None:
        frame = self._frame
        if not frame.get("show"):
            return
        painter = QPainter(self)
        contrast = bool(frame.get("contrast"))
        ink = QColor(255, 255, 255) if contrast else QColor(80, 160, 255)
        painter.setPen(QPen(ink, 2))
        raw_trail = frame.get("trail")
        trail = raw_trail if isinstance(raw_trail, list) else []
        if not frame.get("reduced"):
            previous: tuple[int, int] | None = None
            for point in trail:
                if isinstance(point, (list, tuple)) and len(point) == 2:
                    try:
                        here = (int(point[0]), int(point[1]))
                    except (TypeError, ValueError):
                        continue
                    if previous is not None:
                        painter.drawLine(previous[0], previous[1], here[0], here[1])
                    previous = here
        lines = _lines(frame)
        if not lines:
            painter.end()
            return
        painter.fillRect(12, 12, 280, 18 * len(lines) + 12, QColor(0, 0, 0, 180 if contrast else 120))
        painter.setPen(ink)
        for index, line in enumerate(lines):
            painter.drawText(20, 30 + index * 18, line)
        painter.end()


def _panel_widget(name: str) -> bool:
    return name.startswith(("timeline.", "mediaBrowser.", "panel.menu.Timeline", "panel.menu.MediaBrowser")) or name in {
        "panel.Timeline",
        "panel.MediaBrowser",
    }


def _widget_name(watched: QObject) -> str:
    widget: QWidget | None = watched if isinstance(watched, QWidget) else None
    names: list[str] = []
    while widget is not None:
        name = widget.objectName()
        if name:
            names.append(name)
        widget = widget.parentWidget()
    for name in names:
        if _panel_widget(name):
            return name
    return names[0] if names else ""


def _conflicts(watched: QObject, event: QMouseEvent, code: int) -> bool:
    if event.type() == QEvent.Type.MouseButtonDblClick:
        return True
    if code in (qt_int(Qt.MouseButton.RightButton), qt_int(Qt.MouseButton.MiddleButton)):
        return True
    app = QApplication.instance()
    if isinstance(app, QApplication) and (app.activeModalWidget() is not None or app.activePopupWidget() is not None):
        return True
    widget: QWidget | None = watched if isinstance(watched, QWidget) else None
    protected = (QScrollBar, QSplitterHandle, QLineEdit, QTextEdit, QPlainTextEdit, QAbstractSpinBox, QDialog, QMenu)
    while widget is not None:
        if isinstance(widget, protected):
            return True
        widget = widget.parentWidget()
    return False


def _views(watched: QObject) -> list[QWidget]:
    widget: QWidget | None = watched if isinstance(watched, QWidget) else None
    chain: list[QWidget] = []
    while widget is not None:
        chain.append(widget)
        widget = widget.parentWidget()
    return chain


def _area_view(watched: QObject) -> QAbstractItemView | None:
    for widget in _views(watched):
        if isinstance(widget, QAbstractItemView) and widget.objectName() in _AREA_VIEWS:
            return widget
    return None


def target_at(watched: QObject, global_pos: QPoint) -> dict[str, Any] | None:
    """The object under the pointer (plan §12): a Media Browser file or a Timeline clip."""
    view = _area_view(watched)
    if view is not None:
        index = view.indexAt(view.viewport().mapFromGlobal(global_pos)).siblingAtColumn(0)
        path = index.data(_PATH_ROLE) if index.isValid() else None
        entry = index.data(_ENTRY_ROLE) if index.isValid() else None
        is_dir = isinstance(entry, dict) and bool(entry.get("isDir"))
        if isinstance(path, str) and path and not is_dir:
            return {"kind": "mediaAsset", "path": path}
        return None
    for widget in _views(watched):
        hit = getattr(widget, "hit", None)
        if widget.objectName() == "timeline.canvas" and callable(hit):
            found = hit(widget.mapFromGlobal(global_pos))
            clip = found[1] if isinstance(found, tuple) and len(found) > 1 else None
            ident = clip.get("clip") if isinstance(clip, dict) else None
            if isinstance(ident, int) and not isinstance(ident, bool) and ident >= 0:
                return {"kind": "timelineClip", "clip": ident}
            return None
    return None


def apply_area(view: QAbstractItemView, start: QPoint, end: QPoint, op: str) -> None:
    """Select the rows under the rectangle through the view's own selection model, so the
    panel's selection logic (and its ``mediaBrowser.select``) runs as for a rubber band."""
    model = view.model()
    selection_model = view.selectionModel()
    if model is None or selection_model is None:
        return
    viewport = view.viewport()
    rect = QRect(viewport.mapFromGlobal(start), viewport.mapFromGlobal(end)).normalized()
    selection = QItemSelection()
    for row in range(model.rowCount()):
        index = model.index(row, 0)
        if view.visualRect(index).intersects(rect):
            selection.select(index, index)
    flags = {
        "select": QItemSelectionModel.SelectionFlag.ClearAndSelect,
        "add": QItemSelectionModel.SelectionFlag.Select,
        "deselect": QItemSelectionModel.SelectionFlag.Deselect,
    }.get(op)
    if flags is None:
        return
    selection_model.select(selection, flags | QItemSelectionModel.SelectionFlag.Rows)


def _lines(frame: dict[str, Any]) -> list[str]:
    lines: list[str] = []
    if frame.get("cancelled"):
        lines.append(tr("Cancelled"))
    direction = frame.get("direction")
    if isinstance(direction, str) and direction:
        lines.append(direction)
    hint = frame.get("hint")
    if isinstance(hint, str) and hint:
        lines.append(hint)
    error = frame.get("error")
    if isinstance(error, str) and error:
        lines.append(error)
    return lines


class GestureLayer(QObject):
    """Follows the window size, and feeds the engine only while gestures are armed.

    Armed is off until the user turns it on. While it is off, mouse events are left
    alone, so the timeline and the monitors keep their own behaviour.
    """

    def __init__(self, window: QWidget, engine: Any) -> None:
        super().__init__(window)
        self._window = window
        self._engine = engine
        self._hud = GestureHud(window)
        self._armed = False
        self._down: set[int] = set()
        self._claims: set[int] = set()
        self._area: tuple[QAbstractItemView, QPoint] | None = None
        self._release_at = QPoint()
        # MG5 §2.10 exception (István, 2026-12-01; V-12): GUI buttons in window combinations.
        self._probe_codes: set[int] = set()
        self._button_claims: set[int] = set()
        self._probe: tuple[QWidget, QPoint] | None = None
        self._consumed: set[int] = set()
        self._gui_held: QWidget | None = None
        self._gui_last = QPoint()
        self._synthetic = False
        # MG6: the widget whose engine reply named ``_button_claims`` (a claim is valid only there)
        self._claims_widget: str | None = None
        # MG6: the last mouse event reported, and the widgets it went to, so the copy Qt sends to
        # a parent (propagation) or to the window's own filter is not reported again
        self._last_key: tuple[object, ...] | None = None
        self._last_chain: list[QWidget] = []
        window.installEventFilter(self)
        app = QApplication.instance()
        if app is not None:
            app.installEventFilter(self)
        self.refresh()

    @property
    def hud(self) -> GestureHud:
        return self._hud

    def refresh(self) -> None:
        self._engine.execute("surface.gesture.inspect", {}, on_reply=self._inspected, on_error=lambda _m: None)

    def show_frame(self, frame: dict[str, Any] | None) -> None:
        self._hud.set_frame(frame)

    def eventFilter(self, watched: QObject, event: QEvent) -> bool:
        # Qt can deliver this while the object is being constructed or destroyed.
        window = getattr(self, "_window", None)
        hud = getattr(self, "_hud", None)
        if not isinstance(window, QWidget) or not isinstance(hud, GestureHud) or not hasattr(self, "_down"):
            return False
        if watched is window and event.type() == QEvent.Type.Resize:
            hud.setGeometry(window.rect())
            return False
        if watched is window and event.type() == QEvent.Type.WindowActivate:
            # MG6: arming and new combinations made while the window was inactive (Preferences)
            # reach the layer when it is active again, not only at start
            self.refresh()
            return False
        if not self._armed or self._synthetic:
            return False
        if event.type() == QEvent.Type.WindowDeactivate and watched is window:
            self._send({"op": "focus", "from": "window", "tNs": time.monotonic_ns()})
            self._down.clear()
            self._reset()
            return False
        if event.type() == QEvent.Type.KeyPress and watched is window and self._down:
            key = getattr(event, "key", lambda: None)()
            if key == Qt.Key.Key_Escape:
                self._send({"op": "cancel", "from": "window", "tNs": time.monotonic_ns()})
                self._down.clear()
                self._claims.clear()
            return False
        if isinstance(event, QWheelEvent):
            return self._wheel(watched, event)
        if not isinstance(event, QMouseEvent):
            return False
        if self._repeated(watched, event):
            return False
        if self._gui_window(watched, event):
            return True
        self._observe(watched, event)
        return False

    def _repeated(self, watched: QObject, event: QMouseEvent) -> bool:
        """MG6: True for the copy of the last reported event that Qt hands to a parent widget
        (an ignored press, move or release propagates) or to the window's own filter. The first
        delivery, to the widget under the pointer, is the one reported (as in MG4)."""
        point = event.globalPosition()
        key: tuple[object, ...] = (
            qt_int(event.type()),
            qt_int(event.button()),
            qt_int(event.buttons()),
            qt_int(event.modifiers()),
            point.x(),
            point.y(),
            event.timestamp(),
        )
        if key == self._last_key and any(watched is widget for widget in self._last_chain):
            return True
        self._last_key = key
        self._last_chain = _views(watched)
        return False

    def _reset(self) -> None:
        self._claims.clear()
        self._button_claims.clear()
        self._consumed.clear()
        self._probe = None
        self._gui_held = None

    def _gui_window(self, watched: QObject, event: QMouseEvent) -> bool:
        """MG5 §2.10 exception (István, 2026-12-01; V-12). A primary press that may start a
        configured combination is reported as a probe and still goes to the panel. A press the
        engine claimed (it completes a two-button combination in the active context) is taken
        from the panel; once the primary joins a combination, the panel sees no more moves and
        gets its release at the last point it saw. Returns True to consume the event.
        Without a configured combination nothing here applies, and the MG4 path is unchanged."""
        kind = event.type()
        code = qt_int(event.button())
        primary = qt_int(Qt.MouseButton.LeftButton)
        gui_codes = (primary, qt_int(Qt.MouseButton.RightButton), qt_int(Qt.MouseButton.MiddleButton))
        if kind == QEvent.Type.MouseButtonDblClick:
            return code in self._consumed or (code == primary and self._gui_held is not None)
        if kind == QEvent.Type.MouseMove:
            if self._gui_held is not None:
                self._send(self._sample("move", event, 0, watched))
                return True
            if self._probe is not None and not self._down:
                self._gui_last = event.globalPosition().toPoint()
            return False
        if kind == QEvent.Type.MouseButtonPress:
            if code in self._down or (code == primary and self._probe is not None):
                return False  # the same press, propagated to a parent
            if self._claimable(watched, event, code):
                body = self._sample("press", event, code, watched)
                body["claimed"] = True
                body["conflict"] = False
                if self._probe is not None:
                    self._gui_held, _start = self._probe
                    self._probe = None
                    self._down.add(primary)
                self._down.add(code)
                self._send(body)
                if code in gui_codes:
                    self._consumed.add(code)
                    event.accept()
                    return True
                return False
            if code == primary and not self._down and primary in self._probe_codes and self._probe_ok(watched, event):
                global_pos = event.globalPosition().toPoint()
                body = self._sample("press", event, code, watched)
                body["probe"] = True
                target = target_at(watched, global_pos)
                if target is not None:
                    body["target"] = target
                view = _area_view(watched)
                self._area = (view, global_pos) if view is not None else None
                if isinstance(watched, QWidget):
                    self._probe = (watched, global_pos)
                    self._gui_last = global_pos
                    self._send_probe(body)
            return False
        if kind != QEvent.Type.MouseButtonRelease:
            return False
        if code in self._consumed:
            self._consumed.discard(code)
            self._release(event, code, watched)
            return True
        if code == primary and self._gui_held is not None:
            grab = self._gui_held
            self._gui_held = None
            self._release(event, code, watched)
            local = QPointF(grab.mapFromGlobal(self._gui_last))
            synthetic = QMouseEvent(
                QEvent.Type.MouseButtonRelease,
                local,
                QPointF(self._gui_last),
                Qt.MouseButton.LeftButton,
                event.buttons() & ~Qt.MouseButton.LeftButton,
                event.modifiers(),
            )
            self._synthetic = True
            try:
                QApplication.sendEvent(grab, synthetic)
            finally:
                self._synthetic = False
            return True
        if code == primary and self._probe is not None and primary not in self._down:
            self._probe = None
            self._area = None
            self._send_probe(self._sample("release", event, code, watched))
        return False

    def _release(self, event: QMouseEvent, code: int, watched: QObject) -> None:
        self._down.discard(code)
        self._release_at = event.globalPosition().toPoint()
        body = self._sample("release", event, code, watched)
        if not self._down:
            self._reset()
        self._send(body)

    def _probe_ok(self, watched: QObject, event: QMouseEvent) -> bool:
        return qt_int(event.modifiers()) == 0 and not _conflicts(watched, event, 0)

    def _claimable(self, watched: QObject, event: QMouseEvent, code: int) -> bool:
        if code == 0 or code not in self._button_claims or not (self._down or self._probe is not None):
            return False
        if not self._probe_ok(watched, event):
            return False
        if _widget_name(watched) != self._claims_widget:
            return False  # MG6: the claims were named for another panel (another context)
        if self._probe is not None:
            moved = (event.globalPosition().toPoint() - self._probe[1]).manhattanLength()
            if moved > QApplication.startDragDistance():
                return False  # the panel is already dragging with the primary
        return True

    def _send_probe(self, body: dict[str, Any]) -> None:
        widget = str(body.get("widget") or "")
        self._engine.execute(
            "surface.gesture.sample",
            body,
            on_reply=lambda state, binary: self._probed(state, binary, widget),
            on_error=lambda _m: None,
        )

    def _probed(self, state: Any, _binary: Any, widget: str | None = None) -> None:
        if isinstance(state, dict):
            self._armed = bool(state.get("armed"))
            self._read_codes(state, widget)

    def _read_codes(self, state: dict[str, Any], widget: str | None) -> None:
        """``probeCodes`` hold anywhere; ``buttonClaims`` only for the widget of the sample they
        answer (MG6: a claim named for one panel is not used over another)."""
        for key, store in (("probeCodes", self._probe_codes), ("buttonClaims", self._button_claims)):
            values = state.get(key)
            if key == "buttonClaims" and widget is None:
                continue
            if isinstance(values, list):
                store.clear()
                store.update(value for value in values if isinstance(value, int) and not isinstance(value, bool))
                if key == "buttonClaims":
                    self._claims_widget = widget

    def _observe(self, watched: QObject, event: QMouseEvent) -> None:
        kind = event.type()
        code = qt_int(event.button())
        # A double-click, the menu button and the middle button stay with the panels.
        # The sample is only a report: this filter never accepts the event.
        if kind == QEvent.Type.MouseButtonDblClick:
            self._send(self._sample("cancel", event, code, watched))
            self._down.clear()
            return
        primary = qt_int(Qt.MouseButton.LeftButton)
        if kind == QEvent.Type.MouseButtonPress and code not in (0, primary):
            body = self._sample("press", event, code, watched)
            if not self._down:
                # MG5: the stroke starts here, so the object under the pointer is its target.
                global_pos = event.globalPosition().toPoint()
                target = target_at(watched, global_pos)
                if target is not None:
                    body["target"] = target
                view = _area_view(watched)
                self._area = (view, global_pos) if view is not None else None
            self._down.add(code)
            self._send(body)
        elif kind == QEvent.Type.MouseButtonRelease and code in self._down:
            self._down.discard(code)
            self._release_at = event.globalPosition().toPoint()
            if not self._down:
                self._reset()
            self._send(self._sample("release", event, code, watched))
        elif kind == QEvent.Type.MouseMove and self._down:
            self._send(self._sample("move", event, 0, watched))

    def _sample(self, op: str, event: QMouseEvent, code: int, watched: QObject) -> dict[str, Any]:
        # MG6 D2 (István, 2026-12-01): window coordinates, the HUD's own, so the trail is drawn
        # where the pointer went and not shifted by the panel's place in the window
        pos = self._window.mapFromGlobal(event.globalPosition())
        # Qt's modifier flags do not fit the engine's u8. A modified click stays with the widget.
        modified = qt_int(event.modifiers()) != 0
        body: dict[str, Any] = {
            "op": op,
            "x": int(pos.x()),
            "y": int(pos.y()),
            "tNs": time.monotonic_ns(),
            "from": "window",
            "modifiers": 0,
            "widget": _widget_name(watched),
            "conflict": _conflicts(watched, event, code) or modified,
        }
        if op not in ("move", "cancel"):
            body["code"] = code
        return body

    def _wheel(self, watched: QObject, event: QWheelEvent) -> bool:
        """Take the wheel only while a gesture button is down and the engine claimed the held
        buttons with these modifiers. Otherwise the panel scrolls and zooms as before (V-12)."""
        if not self._down:
            return False
        modifiers = engine_modifiers(event.modifiers())
        if modifiers not in self._claims:
            return False
        app = QApplication.instance()
        if isinstance(app, QApplication) and (app.activeModalWidget() is not None or app.activePopupWidget() is not None):
            return False
        delta = event.angleDelta()
        self._send(
            {
                "op": "wheel",
                "dx": int(delta.x()),
                "dy": int(delta.y()),
                "tNs": time.monotonic_ns(),
                "from": "window",
                "modifiers": modifiers,
                "widget": _widget_name(watched),
            }
        )
        event.accept()
        return True

    def _send(self, body: dict[str, Any]) -> None:
        widget = body.get("widget")
        name = str(widget) if isinstance(widget, str) else None
        self._engine.execute(
            "surface.gesture.sample",
            body,
            on_reply=lambda state, binary: self._sampled(state, binary, name),
            on_error=lambda _m: None,
        )

    def _inspected(self, state: Any, _binary: Any) -> None:
        if isinstance(state, dict):
            self._armed = bool(state.get("armed"))
            self._read_codes(state, None)
            frame = state.get("hudFrame")
            self.show_frame(frame if isinstance(frame, dict) else None)

    def _sampled(self, state: Any, _binary: Any, widget: str | None = None) -> None:
        if isinstance(state, dict):
            self._armed = bool(state.get("armed"))
            self._read_codes(state, widget)
            claims = state.get("wheelClaims")
            if isinstance(claims, list) and self._down:
                self._claims = {value for value in claims if isinstance(value, int) and not isinstance(value, bool)}
            area = state.get("area")
            if isinstance(area, dict) and self._area is not None:
                view, start = self._area
                self._area = None
                apply_area(view, start, self._release_at, str(area.get("op") or ""))
            frame = state.get("hudFrame")
            self.show_frame(frame if isinstance(frame, dict) else None)
