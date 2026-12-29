# SPDX-License-Identifier: GPL-3.0-or-later
"""The Screenplay panel against an in-memory ``story.*`` engine and the real ``cfa4-screenplay``.

Skips without PySide6 or without the built program (``cargo build -p cfa4-screenplay``).
"""

from __future__ import annotations

import copy
import os
import time
from collections.abc import Callable
from typing import Any

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
pytest.importorskip("PySide6")

from cfa4_qt.studios.screenplay import program  # noqa: E402
from cfa4_qt.studios.screenplay.panel import ScreenplayPanel, story_id  # noqa: E402
from PySide6.QtCore import QTimer  # noqa: E402
from PySide6.QtWidgets import QApplication, QMessageBox  # noqa: E402

pytestmark = pytest.mark.skipif(program.locate() is None, reason="cfa4-screenplay is not built")


@pytest.fixture(scope="module")
def app() -> QApplication:
    existing = QApplication.instance()
    return existing if isinstance(existing, QApplication) else QApplication([])


class Engine:
    """The part of the editor's ``story.*`` methods the panel uses."""

    def __init__(self) -> None:
        self.stories: dict[str, dict[str, list[dict[str, Any]]]] = {}
        self.parents: dict[tuple[str, str], str] = {}

    def call(
        self, method: str, params: dict[str, Any], on_reply: Callable[..., None], on_error: Callable[[str], None]
    ) -> None:
        sent = copy.deepcopy(params)
        QTimer.singleShot(0, lambda: self._answer(method, sent, on_reply, on_error))

    def _answer(
        self, method: str, p: dict[str, Any], on_reply: Callable[..., None], on_error: Callable[[str], None]
    ) -> None:
        story = p.get("storyId", "")
        rev = {"revision": 1, "contentHash": p.get("contentHash"), "doc": p.get("doc")}
        if method == "story.screenplay.list":
            on_reply({"screenplays": [{"storyId": s} for s in self.stories]}, None)
        elif method == "story.screenplay.create":
            if story in self.stories:
                return on_error("STORY_EXISTS")
            self.stories[story] = {"main": [rev]}
            on_reply({}, None)
        elif method == "story.branch.list":
            on_reply({"branches": [{"branchId": b} for b in self.stories[story]]}, None)
        elif method == "story.branch.fork":
            assert any(r["contentHash"] == p["parentSha256"] for r in self.stories[story][p["parentBranch"]])
            self.stories[story][p["branchId"]] = [rev]
            on_reply({}, None)
        elif method == "story.revision.load":
            on_reply(copy.deepcopy(self.stories[story][p["branchId"]][-1]), None)
        elif method == "story.revision.save":
            revisions = self.stories[story][p["branchId"]]
            if p["expectedHead"] != len(revisions):
                return on_error("STORY_CONFLICT")
            revisions.append({**rev, "revision": len(revisions) + 1})
            on_reply({"revision": len(revisions)}, None)
        else:
            on_error(f"unknown method {method}")


class Host:
    def __init__(self) -> None:
        self.engine = Engine()
        self.errors: list[str] = []

    def log(self, message: str, error: bool = False) -> None:
        if error:
            self.errors.append(message)


def wait(app: QApplication, done: Callable[[], bool]) -> None:
    deadline = time.monotonic() + 20
    while not done():
        assert time.monotonic() < deadline, "timed out"
        app.processEvents()
        time.sleep(0.005)


def test_story_id() -> None:
    assert story_id("Őszi történet 2.") == "Oszi-tortenet-2"
    assert story_id("???") == "screenplay"
    assert len(story_id("a" * 200)) == 80


def test_create_edit_branch_and_export(app: QApplication, tmp_path: Any) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    source = tmp_path / "in.fountain"
    source.write_text("INT. KONYHA - NAP\n\nANNA\nSzia.\n", encoding="utf-8")
    panel.create_screenplay("Első próba", "FEATURE", source)
    wait(app, lambda: panel.doc is not None)
    assert (panel.story, panel.branch, panel.head) == ("Elso-proba", "main", 1)
    assert "Title: Első próba" in panel.editor.toPlainText()
    assert not panel.dirty and not panel.save_button.isEnabled()
    assert panel.stories.currentText() == "Elso-proba"  # listed although it was opened meanwhile

    panel.editor.appendPlainText("\nEXT. KERT - ESTE\n\nCsend.\n")
    assert panel.save_button.isEnabled()
    panel.save()
    wait(app, lambda: panel.head == 2)
    assert not panel.dirty
    assert panel.doc is not None and len(panel.doc["scenes"]) == 2

    panel.fork("masik")
    wait(app, lambda: panel.branch == "masik" and panel.doc is not None)
    assert panel.head == 1
    assert list(host.engine.stories["Elso-proba"]) == ["main", "masik"]

    for form, needle in (("fountain", "ANNA"), ("fdx", "Anna".upper()), ("json", '"scenes"')):
        path = tmp_path / f"out.{form}"
        panel.export_to(str(path), form)
        wait(app, path.is_file)
        assert needle in path.read_text(encoding="utf-8")
    assert host.errors == []


def test_refused_save_keeps_the_text(app: QApplication) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    panel.create_screenplay("x", "OTHER")
    wait(app, lambda: panel.doc is not None)
    host.engine.stories["x"]["main"].append(host.engine.stories["x"]["main"][0])  # someone else saved
    panel.editor.appendPlainText("INT. A - DAY\n")
    panel.save()
    wait(app, lambda: bool(host.errors))
    assert panel.dirty and "INT. A - DAY" in panel.editor.toPlainText()


def test_unsupported_syntax_needs_consent(app: QApplication, monkeypatch: pytest.MonkeyPatch) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    panel.create_screenplay("y", "OTHER")
    wait(app, lambda: panel.doc is not None)
    asked: list[str] = []

    def refuse(_parent: Any, title: str, *_args: Any) -> QMessageBox.StandardButton:
        asked.append(title)
        return QMessageBox.StandardButton.No

    monkeypatch.setattr(QMessageBox, "question", refuse)
    panel.editor.appendPlainText("INT. A - DAY\n\n[[note]]\n")
    panel.save()
    wait(app, lambda: bool(asked))
    assert panel.head == 1 and panel.dirty
