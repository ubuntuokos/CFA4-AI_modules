"""AC-17 of CFA4-CONTROL-SURFACE-GESTURE-001 (István Horváth, 2026-12-05): every V-19 command a gesture may
run is reachable from a menu item AND a key in the Qt6 GUI, except ``mediaBrowser.select``, the approved
exception (no menu item, no key: it picks the Media Browser entry under the pointer, which only a pointer or
a path parameter can name).

A fake engine stands in for the real one (as in test_qt_gui.py): it lists the engine commands with their menus
and keys as the real ``command.list`` does, answers ``shortcuts.registerExternal`` / ``shortcuts.list`` with the
keys of the engine's own CFA4_PANEL table (parsed from ``crates/engine/src/shortcut_presets.rs``, so the table is
the single source) and records every command the window runs. The engine side (key resolution, scope, conflicts
on macOS, Windows and Linux; File > Import from Media Browser) is covered by the Rust tests.
"""

from __future__ import annotations

import json
import os
import re
import stat
from pathlib import Path
from types import SimpleNamespace
from typing import TYPE_CHECKING, Any

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
if TYPE_CHECKING:
    from PySide6 import QtCore, QtGui, QtWidgets
else:
    QtCore = pytest.importorskip("PySide6.QtCore", exc_type=ImportError)
    QtGui = pytest.importorskip("PySide6.QtGui", exc_type=ImportError)
    QtWidgets = pytest.importorskip("PySide6.QtWidgets", exc_type=ImportError)

from cfa4_qt.commands import qt_shortcut  # noqa: E402
from cfa4_qt.engine import EngineClient  # noqa: E402
from cfa4_qt.main_window import AC17_COMMANDS, MainWindow  # noqa: E402

from test_qt_gui import FAKE_ENGINE, wait_until  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
PRESETS = ROOT / "crates/engine/src/shortcut_presets.rs"

# the V-19 list (MG0 decision 6, option C) and where each command is reached from
V19 = [
    "mediaBrowser.navigate",
    "mediaBrowser.select",
    "mediaBrowser.openInSource",
    "mediaBrowser.favorite",
    "mediaBrowser.import",
    "view.zoomIn",
    "view.zoomOut",
    "view.zoomToSequence",
    "audio.toggleScrubbing",
    "effects.apply",
    "effects.remove",
    "timeline.toggleMuteTargetedAudio",
    "timeline.toggleSoloTargetedAudio",
]
EXCEPTION = "mediaBrowser.select"

ENGINE_COMMANDS = [
    # (id, label, menu, keys the engine resolves on Linux)
    ("file.importFromMediaBrowser", "Import from Media Browser", ["File"], ["Cmd+Alt+I"]),
    ("clip.enable", "Enable", ["Clip"], ["Shift+E"]),
    ("audio.toggleScrubbing", "Toggle Audio During Scrubbing", [], ["Shift+S"]),
    # off macOS the engine drops Ctrl+Alt+M / Ctrl+Alt+S (Cmd+Alt+M and Cmd+Alt+S are taken): no key there
    ("timeline.toggleMuteTargetedAudio", "Toggle Mute for All Targeted Audio Tracks", [], []),
    ("timeline.toggleSoloTargetedAudio", "Toggle Solo for All Targeted Audio Tracks", [], []),
    ("effects.apply", "Apply Effect", [], []),
    ("effects.remove", "Remove Effect", [], []),
    ("mediaBrowser.navigate", "Navigate", [], []),
    ("mediaBrowser.select", "Select", [], []),
    ("mediaBrowser.favorite", "Favorite", [], []),
    ("mediaBrowser.import", "Import", [], []),
    ("mediaBrowser.openInSource", "Open In Source Monitor", [], []),
]


def cfa4_panel_table() -> list[tuple[str, str, str]]:
    """The engine's CFA4_PANEL table: (command, keys, panel)."""
    text = PRESETS.read_text(encoding="utf-8")
    body = text.split("pub const CFA4_PANEL: &[Entry] = &[", 1)[1].split("\n];", 1)[0]
    return re.findall(r'^\s*\("([^"]+)", "([^"]+)", "([^"]*)"\),', body, re.M)


def engine_source() -> str:
    items = (
        "".join(
            "        "
            + json.dumps(
                {
                    "id": i,
                    "label": label,
                    "menu": menu,
                    "shortcut": keys[0] if keys else None,
                    "shortcuts": keys,
                    "params": "{}",
                    "enabled": True,
                }
            )
            + ",\n"
            for i, label, menu, keys in ENGINE_COMMANDS
        )
        .replace("true", "True")
        .replace("null", "None")
    )
    src = FAKE_ENGINE.lstrip()
    assert "commands = [\n" in src
    src = src.replace("commands = [\n", "commands = [\n" + items.replace("        ", "    "), 1)
    old = '        else:\n            send({"id": rid, "ok": False, "error": f"unknown command `{c}`"})'
    assert old in src
    new = """        elif c == "shortcuts.registerExternal":
            send({"id": rid, "ok": True, "result": {"registered": len(cp.get("commands") or [])}})
        elif c == "shortcuts.list":
            send({"id": rid, "ok": True, "result": json.load(open(__import__("os").environ["AC17_ROWS"]))})
        elif c.split(".")[0] in ("effects", "mediaBrowser", "presets", "lumetri", "audio", "timeline", "file", "clip"):
            open(__import__("os").environ["AC17_LOG"], "a").write(json.dumps([c, cp]) + "\\n")
            send({"id": rid, "ok": True, "result": None})
"""
    return src.replace(old, new + old, 1)


@pytest.fixture(scope="module")
def app() -> Any:
    return QtWidgets.QApplication.instance() or QtWidgets.QApplication([])


@pytest.fixture
def win(app: Any, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Any:
    fake = tmp_path / "fake-cfa4-cli"
    fake.write_text(engine_source(), encoding="utf-8")
    fake.chmod(fake.stat().st_mode | stat.S_IXUSR)
    # what the engine's shortcuts.list says for the Qt-run commands: their CFA4_PANEL keys (panel "" = application-wide)
    rows: dict[str, list[dict[str, str]]] = {}
    for cid, keys, panel in cfa4_panel_table():
        if cid in AC17_COMMANDS:
            rows.setdefault(cid, []).append({"keys": keys, **({"panel": panel} if panel else {})})
    # a registered command's own default key comes back too (the zoom keys egui's menus.rs gives them)
    for cid, key in (("view.zoomIn", "="), ("view.zoomOut", "-"), ("view.zoomToSequence", "\\")):
        rows[cid] = [{"keys": key}]
    rows_file = tmp_path / "rows.json"
    rows_file.write_text(json.dumps([{"id": cid, "shortcuts": binds} for cid, binds in rows.items()]), encoding="utf-8")
    log = tmp_path / "log.jsonl"
    monkeypatch.setenv("AC17_ROWS", str(rows_file))
    monkeypatch.setenv("AC17_LOG", str(log))
    settings = QtCore.QSettings(str(tmp_path / "s.ini"), QtCore.QSettings.Format.IniFormat)
    engine = EngineClient(fake)
    window = MainWindow(engine, settings)
    window.resize(1400, 900)
    window.show()
    window.activateWindow()
    engine.start()
    window._ac17_log = log  # type: ignore[attr-defined]
    assert wait_until(
        app, lambda: "file.importFromMediaBrowser" in window.registry.actions and bool(window.local_panel_keys)
    ), "engine answered"
    assert wait_until(app, lambda: window.findChild(QtGui.QAction, "shortcut.Alt+Left") is not None)
    yield window
    window._quit_confirmed = True
    window.close()
    wait_until(app, lambda: False, 100)
    window.deleteLater()
    QtCore.QCoreApplication.sendPostedEvents(None, QtCore.QEvent.Type.DeferredDelete)


RUNS = {
    "audio.toggleScrubbing",
    "timeline.toggleMuteTargetedAudio",
    "timeline.toggleSoloTargetedAudio",
    "file.importFromMediaBrowser",
    "effects.apply",
    "effects.remove",
    "mediaBrowser.navigate",
    "mediaBrowser.favorite",
}


def ran(win: Any) -> list[tuple[str, dict[str, Any]]]:
    path: Path = win._ac17_log
    if not path.exists():
        return []
    # the window's own start-up queries (presets.list, mediaBrowser.roots …) are not what the items run
    return [
        (c, p) for c, p in (json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()) if c in RUNS
    ]


def menu_named(win: Any, name: str) -> QtWidgets.QMenu:
    found: QtWidgets.QMenu | None = next(
        (a.menu() for a in win.menuBar().actions() if a.menu() and a.menu().objectName() == name), None
    )
    if found is None:  # a submenu
        found = win.findChild(QtWidgets.QMenu, name)
    assert found is not None, name
    return found


def action_in(menu: QtWidgets.QMenu, name: str) -> QtGui.QAction:
    found = next((a for a in menu.actions() if a.objectName() == name), None)
    assert found is not None, (name, [a.objectName() for a in menu.actions()])
    return found


def focus(app: Any, win: Any, widget: QtWidgets.QWidget) -> None:
    widget.setFocus()
    assert wait_until(app, lambda: QtWidgets.QApplication.focusWidget() is widget, 2_000)


def keys_of(win: Any, cid: str) -> list[str]:
    """The Qt keys an action of the command carries (application-wide)."""
    action = win.registry.actions.get(cid) or win.registry.local_actions.get(cid)
    assert action is not None, cid
    return [s.toString() for s in action.shortcuts()]


def test_ac17_table_matches_the_engines_key_table() -> None:
    """The Qt-only ids, their keys and scopes are the engine's CFA4_PANEL entries (the Rust test pins how they resolve)."""
    table = {cid: (keys, panel) for cid, keys, panel in cfa4_panel_table()}
    assert {cid: table[cid] for cid in AC17_COMMANDS} == {
        "mediaBrowser.goBack": ("Alt+Left", "Media Browser"),
        "mediaBrowser.goForward": ("Alt+Right", "Media Browser"),
        "mediaBrowser.goUp": ("Alt+Up", "Media Browser"),
        "mediaBrowser.toggleFavorite": ("Alt+Shift+F", "Media Browser"),
        "effects.applySelected": ("Alt+Shift+E", ""),
        "effects.removeSelected": ("Cmd+Alt+Shift+E", ""),
    }
    # mute / solo keys of the table (macOS: the Control key); off macOS the engine leaves them out (open decision)
    assert table["timeline.toggleMuteTargetedAudio"] == ("Ctrl+Alt+M", "")
    assert table["timeline.toggleSoloTargetedAudio"] == ("Ctrl+Alt+S", "")
    qt_only = re.search(r"pub const QT_ONLY: &\[&str\] = &\[(.*?)\];", PRESETS.read_text(encoding="utf-8"), re.S)
    assert qt_only is not None
    listed = set(re.findall(r'"([^"]+)"', re.sub(r"//[^\n]*", "", qt_only.group(1))))
    assert set(AC17_COMMANDS) <= listed, "the engine's QT_ONLY list names every Qt-only AC-17 id"


def test_every_v19_command_has_a_menu_item_and_a_key_except_the_select_exception(app: Any, win: Any) -> None:
    sequence, clip, file_menu, view = (menu_named(win, f"menu.{n}") for n in ("Sequence", "Clip", "File", "View"))
    media = menu_named(win, "menu.File.Media Browser")
    assert media.title() == "Media Browser"
    # the submenu follows File ▸ Import from Media Browser; Quit stays the last item
    items = file_menu.actions()
    imp = action_in(file_menu, "command.file.importFromMediaBrowser")
    assert items[items.index(imp) + 1].menu() is media
    assert items[-1] is win.quit_action
    # (menu action, the keys it answers to: application-wide, or (key, panel) scoped)
    reached: dict[str, list[tuple[QtGui.QAction, list[str], tuple[str, str] | None]]] = {
        "mediaBrowser.navigate": [
            (action_in(media, "shortcut.mediaBrowser.goBack"), [], ("Alt+Left", "Media Browser")),
            (action_in(media, "shortcut.mediaBrowser.goForward"), [], ("Alt+Right", "Media Browser")),
            (action_in(media, "shortcut.mediaBrowser.goUp"), [], ("Alt+Up", "Media Browser")),
        ],
        "mediaBrowser.favorite": [
            (action_in(media, "shortcut.mediaBrowser.toggleFavorite"), [], ("Alt+Shift+F", "Media Browser"))
        ],
        # File ▸ Import from Media Browser runs mediaBrowser.import (the engine test pins it); its key is Cmd+Alt+I
        "mediaBrowser.import": [(action_in(file_menu, "command.file.importFromMediaBrowser"), ["Ctrl+Alt+I"], None)],
        "view.zoomIn": [(action_in(view, "qt.view.zoomIn"), ["="], None)],
        "view.zoomOut": [(action_in(view, "qt.view.zoomOut"), ["-"], None)],
        "view.zoomToSequence": [(action_in(view, "qt.view.zoomToSequence"), ["\\"], None)],
        "audio.toggleScrubbing": [(action_in(sequence, "command.audio.toggleScrubbing"), ["Shift+S"], None)],
        "effects.apply": [(action_in(clip, "shortcut.effects.applySelected"), ["Alt+Shift+E"], None)],
        "effects.remove": [(action_in(clip, "shortcut.effects.removeSelected"), ["Ctrl+Alt+Shift+E"], None)],
        # mute / solo: a menu item; the engine gives them a key on macOS only (see the Rust test)
        "timeline.toggleMuteTargetedAudio": [
            (action_in(sequence, "command.timeline.toggleMuteTargetedAudio"), [], None)
        ],
        "timeline.toggleSoloTargetedAudio": [
            (action_in(sequence, "command.timeline.toggleSoloTargetedAudio"), [], None)
        ],
    }
    for cid in V19:
        if cid in (EXCEPTION, "mediaBrowser.openInSource"):
            continue
        assert cid in reached, f"{cid} has no menu item"
        for action, keys, scoped in reached[cid]:
            assert action.text(), cid
            for k in keys:
                assert QtGui.QKeySequence(qt_shortcut(k)) in action.shortcuts(), (
                    cid,
                    k,
                    [x.toString() for x in action.shortcuts()],
                )
            if scoped:
                key, panel = scoped
                q = qt_shortcut(key)
                # scoped: no window-wide shortcut on the action, a dispatcher picks it by the focused panel
                assert not action.shortcuts(), cid
                assert win.findChild(QtGui.QAction, f"shortcut.{q}") is not None, (cid, q)
                assert (key, panel) in win.local_panel_keys[_local_id(action)], cid
    # the menu entries carry the Hungarian-capable labels of the catalog and show their keys
    assert action_in(media, "shortcut.mediaBrowser.goBack").text().endswith("Alt+Left")
    assert action_in(clip, "shortcut.effects.applySelected").text().startswith("Apply Effect")
    # Open In Source Monitor keeps its Media Browser panel menu item and its Shift+O key
    assert any(r == ("mediaBrowser.openInSource", "Shift+O", "Media Browser") for r in _premiere_panel_table())
    # the exception: mediaBrowser.select has no menu item and no key
    everything = [a.objectName() for m in win.findChildren(QtWidgets.QMenu) for a in m.actions()]
    assert not any("mediaBrowser.select" in n or n.endswith(".select") for n in everything)
    assert all(cid != EXCEPTION for cid, _k, _p in cfa4_panel_table() + _premiere_panel_table())
    assert EXCEPTION in V19


def _local_id(action: QtGui.QAction) -> str:
    return action.objectName().removeprefix("shortcut.")


def _premiere_panel_table() -> list[tuple[str, str, str]]:
    text = PRESETS.read_text(encoding="utf-8")
    body = text.split("pub const PREMIERE_PANEL: &[Entry] = &[", 1)[1].split("\n];", 1)[0]
    return re.findall(r'^\s*\("([^"]+)", "([^"]+)", "([^"]*)"\),', body, re.M)


def test_the_menu_items_run_the_commands(app: Any, win: Any) -> None:
    sequence, file_menu = menu_named(win, "menu.Sequence"), menu_named(win, "menu.File")
    for cid in ("audio.toggleScrubbing", "timeline.toggleMuteTargetedAudio", "timeline.toggleSoloTargetedAudio"):
        action_in(sequence, f"command.{cid}").trigger()
    action_in(file_menu, "command.file.importFromMediaBrowser").trigger()
    assert wait_until(app, lambda: len(ran(win)) >= 4, 3_000), ran(win)
    done = [c for c, _p in ran(win)]
    assert done == [
        "audio.toggleScrubbing",
        "timeline.toggleMuteTargetedAudio",
        "timeline.toggleSoloTargetedAudio",
        "file.importFromMediaBrowser",
    ]
    # zoom runs in the timeline as its + and − buttons
    canvas = win.timeline.canvas
    canvas.pps = 100.0
    action_in(menu_named(win, "menu.View"), "qt.view.zoomIn").trigger()
    assert canvas.pps == pytest.approx(125.0)
    action_in(menu_named(win, "menu.View"), "qt.view.zoomOut").trigger()
    assert canvas.pps == pytest.approx(100.0)


def test_the_media_browser_menu_and_its_scoped_keys(app: Any, win: Any) -> None:
    panel = win.media_browser
    media = menu_named(win, "menu.File.Media Browser")
    labels = [a.text().partition("\t")[0] for a in media.actions()]
    assert labels == ["Go Back", "Go Forward", "Up One Level", "Add to Favorites"]
    # nowhere to go: the Go items are grey, as the toolbar's buttons
    panel.set_state({"dir": "/home/me", "canBack": True, "canForward": False, "canUp": True, "favorite": False})
    media.aboutToShow.emit()
    enabled = {a.objectName(): a.isEnabled() for a in media.actions()}
    assert enabled == {
        "shortcut.mediaBrowser.goBack": True,
        "shortcut.mediaBrowser.goForward": False,
        "shortcut.mediaBrowser.goUp": True,
        "shortcut.mediaBrowser.toggleFavorite": True,
    }
    action_in(media, "shortcut.mediaBrowser.goBack").trigger()
    action_in(media, "shortcut.mediaBrowser.goForward").trigger()
    action_in(media, "shortcut.mediaBrowser.goUp").trigger()
    action_in(media, "shortcut.mediaBrowser.toggleFavorite").trigger()
    assert wait_until(app, lambda: len(ran(win)) >= 3, 3_000)
    assert ran(win) == [
        ("mediaBrowser.navigate", {"back": True}),
        ("mediaBrowser.navigate", {"up": True}),
        ("mediaBrowser.favorite", {"remove": False}),
    ]
    # the favorite item names the opposite once the folder is one
    panel.set_state({"dir": "/home/me", "canBack": False, "canForward": False, "canUp": False, "favorite": True})
    media.aboutToShow.emit()
    assert action_in(media, "shortcut.mediaBrowser.toggleFavorite").text().startswith("Remove from Favorites")
    # the keys: only while the Media Browser has focus (the grey of a closed menu does not stop them)
    media.aboutToHide.emit()
    panel.set_state({"dir": "/home/me", "canBack": True, "canForward": True, "canUp": True, "favorite": True})
    log = win._ac17_log
    log.unlink()
    for key, expected in (
        ("Alt+Left", ("mediaBrowser.navigate", {"back": True})),
        ("Alt+Right", ("mediaBrowser.navigate", {"forward": True})),
        ("Alt+Up", ("mediaBrowser.navigate", {"up": True})),
        ("Alt+Shift+F", ("mediaBrowser.favorite", {"remove": True})),
    ):
        dispatcher = win.findChild(QtGui.QAction, f"shortcut.{key}")
        assert dispatcher is not None, key
        focus(app, win, panel.path)
        # the fake engine cannot answer mediaBrowser.inspect, so the panel's own refresh would grey the buttons
        panel.set_state({"dir": "/home/me", "canBack": True, "canForward": True, "canUp": True, "favorite": True})
        dispatcher.trigger()
        assert wait_until(app, lambda e=expected: e in ran(win), 3_000), (key, ran(win))
        before = len(ran(win))
        # focus elsewhere (the Timeline's canvas): the key does nothing
        win.timeline.canvas.setFocus()
        wait_until(app, lambda: QtWidgets.QApplication.focusWidget() is not panel.path, 1_000)
        dispatcher.trigger()
        wait_until(app, lambda: False, 150)
        assert len(ran(win)) == before, key


def test_the_effect_items_and_keys(app: Any, win: Any) -> None:
    clip = menu_named(win, "menu.Clip")
    apply_action = action_in(clip, "shortcut.effects.applySelected")
    remove_action = action_in(clip, "shortcut.effects.removeSelected")
    assert [QtGui.QKeySequence(k) for k in ("Alt+Shift+E",)] == [s for s in apply_action.shortcuts()]
    assert [s.toString() for s in remove_action.shortcuts()] == [QtGui.QKeySequence("Ctrl+Alt+Shift+E").toString()]
    # nothing selected: the engine's own refusals ("need `effect`" / "need `clip`") answer
    apply_action.trigger()
    remove_action.trigger()
    assert wait_until(app, lambda: len(ran(win)) >= 2, 3_000)
    assert ran(win) == [("effects.apply", {}), ("effects.remove", {})]
    # an effect selected in the Effects panel is applied to the selected clips
    assert wait_until(
        app,
        lambda: bool(
            win.effects.tree.findItems(
                "Gaussian Blur", QtCore.Qt.MatchFlag.MatchRecursive | QtCore.Qt.MatchFlag.MatchExactly
            )
        ),
        3_000,
    )
    item = win.effects.tree.findItems(
        "Gaussian Blur", QtCore.Qt.MatchFlag.MatchRecursive | QtCore.Qt.MatchFlag.MatchExactly
    )[0]
    win.effects.tree.setCurrentItem(item)
    apply_action.trigger()
    # the effect selected in Effect Controls is removed (clip and index from its header)
    win.effect_controls.headers = {
        (100, 3): SimpleNamespace(highlight=False),
        (100, 4): SimpleNamespace(highlight=True),
    }
    remove_action.trigger()
    assert wait_until(app, lambda: len(ran(win)) >= 4, 3_000), ran(win)
    assert ran(win)[2:] == [
        ("effects.apply", {"effect": "gaussian_blur"}),
        ("effects.remove", {"clip": 100, "index": 4}),
    ]
    # the key runs the same item application-wide
    key = win.findChild(QtGui.QAction, "shortcut.effects.applySelected")
    assert key is apply_action


def test_the_hungarian_labels_exist() -> None:
    tsv = (ROOT / "i18n/hu.tsv").read_text(encoding="utf-8")
    for source, hu in (
        ("Apply Effect", "Effekt alkalmazása"),
        ("Remove Effect", "Effekt eltávolítása"),
        ("Go Back", "Vissza"),
        ("Go Forward", "Előre"),
        ("Up One Level", "Egy szinttel feljebb"),
        ("Media Browser", "Médiaböngésző"),
        ("Add to Favorites", "Hozzáadás a kedvencekhez"),
        ("Remove from Favorites", "Eltávolítás a kedvencek közül"),
        ("Toggle Audio During Scrubbing", "Hang léptetés közben be/ki"),
        ("Toggle Mute for All Targeted Audio Tracks", "Némítás be/ki minden célzott hangsávon"),
        ("Toggle Solo for All Targeted Audio Tracks", "Szóló be/ki minden célzott hangsávon"),
    ):
        assert f"\t{source}\t{hu}\n" in tsv, source
