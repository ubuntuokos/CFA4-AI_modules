"""CFA4-UPSTREAM-SYNC-001 U1-B: upstream UI fixes rewritten for Qt6."""

from __future__ import annotations

import os
from pathlib import Path
from types import SimpleNamespace
from typing import Any, cast

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
pytest.importorskip("PySide6.QtWidgets")

from cfa4_qt.main_window import is_project_file
from cfa4_qt.panels.clip_dialogs import finish
from cfa4_qt.panels.effect_controls import EffectControlsPanel
from cfa4_qt.panels.essential_graphics import GraphicEditor
from cfa4_qt.panels.project import BinView
from cfa4_qt.panels.timeline import Row, TimelineCanvas


def test_track_select_skips_locked_tracks() -> None:
    clips = [{"clip": 1, "start": 0, "end": 10}]
    free = SimpleNamespace(track={"items": clips})
    locked = SimpleNamespace(track={"items": [{"clip": 2, "start": 0, "end": 10}], "locked": True})
    view = cast(TimelineCanvas, SimpleNamespace(rows=[free, locked]))
    assert TimelineCanvas.track_select(view, cast(Row, free), 0, True, False) == [1]
    assert TimelineCanvas.track_select(view, cast(Row, locked), 0, True, True) == []


class _Button:
    enabled: bool | None = None

    def setEnabled(self, on: bool) -> None:
        self.enabled = on


@pytest.mark.parametrize(
    ("items", "bin_id", "automate", "clear"),
    [([], None, False, False), ([3], None, True, True), ([], 7, False, True)],
)
def test_footer_buttons_follow_the_selection(items: list[int], bin_id: int | None, automate: bool, clear: bool) -> None:
    buttons = {"clip.automateToSequence": _Button(), "project.delete": _Button()}
    view: Any = SimpleNamespace(footer_buttons=buttons, selected_bin=bin_id, selected_items=lambda: items)
    BinView.update_footer(view)
    assert buttons["clip.automateToSequence"].enabled is automate
    assert buttons["project.delete"].enabled is clear


def test_untouched_maintain_pitch_is_not_sent() -> None:
    info = {"maintainPitch": False}
    assert "maintainPitch" not in finish("clip.speedDuration", {"speed": 150, "maintainPitch": False}, info)
    assert finish("clip.speedDuration", {"maintainPitch": True}, info)["maintainPitch"] is True


@pytest.mark.parametrize(("pid", "key", "value"), [("stroke", "stroke", True), ("stroke_width", "strokeWidth", 8.0), ("stroke2_type", "stroke2Type", 2)])
def test_a_type_selection_takes_the_stroke_controls(pid: str, key: str, value: object) -> None:
    sent: list[tuple[str, dict[str, Any]]] = []
    panel = SimpleNamespace(scrubbing=lambda: False, send=lambda c, p: sent.append((c, p)))
    editor: Any = SimpleNamespace(layer=0, clip=4, panel=panel, char_range=lambda: (1, 3), window=lambda: None)
    GraphicEditor.set(editor, pid, value)
    assert sent == [("graphics.setCharStyle", {"clip": 4, "layer": 0, "start": 1, "end": 3, "style": {key: value}})]


def test_style_buttons_show_the_selected_characters() -> None:
    data = {"layers": [{"layer": 0, "styles": [{"start": 1, "end": 3, "bold": True}]}]}
    for chars, want in (((1, 3), True), ((0, 3), None), ((3, 5), False)):
        editor: Any = SimpleNamespace(data=data, layer=0, char_range=lambda c=chars: c, param=lambda _p: False)
        assert GraphicEditor.shown(editor, "faux_bold") is want



def _row(kind: str, track_id: int) -> Any:
    return SimpleNamespace(kind=kind, track_id=track_id)


def test_a_drop_previews_every_track_it_fills() -> None:
    v1, v2, a1, a2, a3 = (_row("video", 1), _row("video", 2), _row("audio", 3), _row("audio", 4), _row("audio", 5))
    seq = {"video": [{"id": 1}, {"id": 2}], "audio": [{"id": 3}, {"id": 4}, {"id": 5}]}
    view: Any = SimpleNamespace(sequence=seq, rows=[v2, v1, a1, a2, a3], _drop_preview=(0, v2), _drop_lanes=(1, 2))
    assert TimelineCanvas.drop_rows(view) == [v2, a2, a3]  # V2 pairs with A2; two audio clips
    view._drop_lanes = None
    assert TimelineCanvas.drop_rows(view) == [v2]


@pytest.mark.parametrize(("highlight", "intrinsic", "removed"), [(True, False, True), (True, True, False), (False, False, False)])
def test_clear_in_effect_controls_never_reaches_the_clip(highlight: bool, intrinsic: bool, removed: bool) -> None:
    sent: list[str] = []
    header = SimpleNamespace(highlight=highlight, intrinsic=intrinsic)
    view: Any = SimpleNamespace(has_focus=lambda: True, headers={(1, 0): header}, masks={}, send=lambda c, _p: sent.append(c))
    assert EffectControlsPanel.clear_selected(view) is True
    assert sent == (["effects.remove"] if removed else [])


def test_a_dropped_project_file_is_recognised(tmp_path: Path) -> None:
    project = tmp_path / "Film.FCPROJ"
    project.write_text("{}")
    assert is_project_file(str(project))
    assert not is_project_file(str(tmp_path / "missing.fcproj"))
    assert not is_project_file(str(tmp_path))
