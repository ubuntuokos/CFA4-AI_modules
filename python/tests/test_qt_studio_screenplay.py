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
from cfa4_qt.studios.screenplay.entities import entity_id  # noqa: E402
from cfa4_qt.studios.screenplay.links import links  # noqa: E402
from cfa4_qt.studios.screenplay.panel import ScreenplayPanel, story_id  # noqa: E402
from cfa4_qt.studios.screenplay.storyboard import StoryboardDialog  # noqa: E402
from PySide6.QtCore import Qt, QTimer  # noqa: E402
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
        self.entities: dict[tuple[str, str], list[dict[str, Any]]] = {}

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
            if self.stories.get(story):  # one without a branch only holds the canvas cast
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
            revisions = self.stories[story][p["branchId"]]
            on_reply(copy.deepcopy(revisions[p.get("revision", len(revisions)) - 1]), None)
        elif method == "story.revision.list":
            rows = self.stories[story][p["branchId"]]
            on_reply({"revisions": [{"revision": r["revision"]} for r in reversed(rows)]}, None)
        elif method == "story.revision.save":
            revisions = self.stories[story][p["branchId"]]
            if p["expectedHead"] != len(revisions):
                return on_error("STORY_CONFLICT")
            revisions.append({**rev, "revision": len(revisions) + 1})
            on_reply({"revision": len(revisions)}, None)
        elif method == "story.entity.list":
            rows = [{"entityId": e, "kind": v[-1]["kind"]} for (st, e), v in self.entities.items() if st == story]
            on_reply({"entities": rows}, None)
        elif method == "story.entity.load":
            versions = self.entities[story, p["entityId"]]
            on_reply({**copy.deepcopy(versions[-1]), "version": len(versions)}, None)
        elif method == "story.entity.save":
            versions = self.entities.setdefault((story, p["entityId"]), [])
            if p["expectedVersion"] != len(versions):
                return on_error("STORY_CONFLICT")
            versions.append({"kind": p["kind"], "doc": p["doc"]})
            on_reply({"version": len(versions)}, None)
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
    text = tmp_path / "out.txt"
    panel.export_to(str(text), "text")
    wait(app, text.is_file)
    assert "\n" + " " * 22 + "ANNA\n" + " " * 10 + "Szia.\n" in text.read_text(encoding="utf-8")
    pdf = tmp_path / "out.pdf"
    panel.export_to(str(pdf), "pdf")
    wait(app, pdf.is_file)
    assert pdf.read_bytes().startswith(b"%PDF-")
    assert host.errors == []


def test_typed_text_is_saved_automatically(app: QApplication) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    panel.create_screenplay("auto", "FEATURE")
    wait(app, lambda: panel.doc is not None)
    assert panel.autosave_timer.interval() == 30_000
    panel.autosave_timer.setInterval(10)
    head = panel.head
    panel.editor.setPlainText("INT. KONYHA - NAP\n\nCsend.\n")
    wait(app, lambda: panel.head == head + 1)
    assert not panel.dirty and host.errors == []


def test_a_template_starts_with_a_story_outline(app: QApplication) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    panel.create_screenplay("t", "FEATURE", template="three_act")
    wait(app, lambda: panel.doc is not None)
    assert panel.doc is not None
    assert [(n["kind"], n["title"]) for n in panel.doc["development"]["notes"]] == [
        ("ACT", "Act I: Setup"),
        ("ACT", "Act II: Confrontation"),
        ("ACT", "Act III: Resolution"),
    ]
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


def test_character_and_location_profiles(app: QApplication, tmp_path: Any) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    source = tmp_path / "in.fountain"
    source.write_text("INT. KONYHA - NAP\n\nÉVA (V.O.)\nSzia.\n", encoding="utf-8")
    panel.create_screenplay("p", "FEATURE", source)
    characters, locations = panel.entities["CHARACTER"], panel.entities["LOCATION"]
    wait(app, lambda: characters.list.count() == 1 and locations.list.count() == 1)
    assert locations.list.item(0).text() == "KONYHA"

    characters.select("ÉVA")
    assert characters.current == entity_id("CHARACTER", "ÉVA") and "INT. KONYHA" in characters.scenes.text()
    assert characters.links.text() == "Appears at: KONYHA"
    characters.fields["clothing"].setPlainText("kék kabát")
    characters.fields["motivation"].setPlainText("haza akar jutni")
    characters.save()
    wait(app, lambda: characters.version == 1 and not characters.dirty)
    characters.fields["clothing"].setPlainText("piros kabát")
    characters.save()
    wait(app, lambda: characters.version == 2)

    props = panel.entities["PROP"]
    props.add("régi  kulcs")
    props.fields["description"].setPlainText("rozsdás")
    props.save()
    wait(app, lambda: props.version == 1)

    panel.open("p")
    wait(app, lambda: characters.list.count() == 1 and props.list.count() == 1)
    assert props.list.item(0).text() == "RÉGI KULCS"
    characters.select("ÉVA")
    wait(app, lambda: characters.version == 2)
    assert characters.fields["clothing"].toPlainText() == "piros kabát"
    assert characters.fields["motivation"].toPlainText() == "haza akar jutni"
    assert "environment" in locations.fields and "motivation" not in locations.fields
    assert host.errors == []


def test_entity_id() -> None:
    assert entity_id("LOCATION", "KONYHA") == "L:KONYHA"
    long = entity_id("PROP", "A" * 200)
    assert len(long) == 80 and long != entity_id("PROP", "A" * 201)


def test_scenes_are_listed_shown_and_moved(app: QApplication, tmp_path: Any) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    source = tmp_path / "in.fountain"
    source.write_text("INT. KONYHA - NAP\n\nÉVA\nSzia.\n\nEXT. KERT - ESTE\n\nPÉTER\nHelló.\n", encoding="utf-8")
    panel.create_screenplay("s", "FEATURE", source)
    scenes = panel.scenes

    def cell(row: int, column: int) -> str:
        item = scenes.table.item(row, column)
        return "" if item is None else item.text()

    wait(app, lambda: scenes.table.rowCount() == 2)
    assert [cell(1, c) for c in range(4)] == ["EXT. KERT - ESTE", "KERT", "ESTE", "PÉTER"]

    scenes.table.selectRow(1)
    scenes.open_current()
    assert panel.tabs.currentWidget() is panel.editor
    assert panel.editor.textCursor().block().text() == "EXT. KERT - ESTE"

    head = panel.head
    scenes.up_button.click()
    wait(app, lambda: panel.head == head + 1 and cell(0, 1) == "KERT")
    assert panel.editor.toPlainText().index("KERT") < panel.editor.toPlainText().index("KONYHA")
    assert scenes.current() == 0 and not scenes.up_button.isEnabled() and not panel.dirty
    panel.set_scene_card(scenes._rows[0]["id"], {"function": "fordulat", "state": "vázlat", "comment": "rövidebb"})
    wait(app, lambda: panel.head == head + 2 and scenes._rows[0].get("card", {}).get("state") == "vázlat")
    panel.editor.appendPlainText("\nMég egy sor.")
    panel.save()  # a text edit keeps the card
    wait(app, lambda: panel.head == head + 3 and not panel.dirty and scenes._rows[0].get("card", {}).get("function") == "fordulat")
    head = panel.head - 1
    scenes.table.selectRow(0)
    scenes.number_button.click()
    wait(app, lambda: panel.head == head + 2 and "#2#" in panel.editor.toPlainText())
    assert "KERT - ESTE #1#" in panel.editor.toPlainText()
    panel.editor.appendPlainText("\nVége.")
    assert not scenes.number_button.isEnabled()
    assert not scenes.down_button.isEnabled()
    assert host.errors == []


def test_an_earlier_state_is_restored_as_a_new_revision(app: QApplication) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    panel.create_screenplay("h", "FEATURE", None)
    wait(app, lambda: panel.doc is not None)
    for number, line in enumerate(["INT. ELSO - NAP", "INT. MASODIK - NAP"], start=2):
        panel.editor.setPlainText(line + "\n")
        panel.save()

        def saved(expected: int = number) -> bool:
            return panel.head == expected and not panel.dirty

        wait(app, saved)

    panel.history()
    wait(app, lambda: panel.history_dialog is not None)
    dialog = panel.history_dialog
    assert dialog is not None and dialog.list.count() == 3
    dialog.list.setCurrentRow(0)
    wait(app, lambda: "MASODIK" in dialog.preview.toPlainText())
    assert not dialog.restore_button.isEnabled()  # the current one
    dialog.list.setCurrentRow(1)
    wait(app, lambda: "ELSO" in dialog.preview.toPlainText() and dialog.restore_button.isEnabled())
    dialog.restore_button.click()
    wait(app, lambda: panel.head == 4 and "ELSO" in panel.editor.toPlainText())
    assert "MASODIK" not in panel.editor.toPlainText() and host.errors == []


def test_links_follow_the_script() -> None:
    scenes = [
        {"location": "KITCHEN", "characters": ["ANNA", "BEN"]},
        {"location": "GARDEN", "characters": ["ANNA", "BEN"]},
        {"location": "KITCHEN", "characters": ["ANNA", "CARL"]},
        {"location": "", "characters": ["DORA"]},
    ]
    characters, locations = links(scenes)
    assert characters["ANNA"] == ["Shares scenes with: BEN (2), CARL", "Appears at: KITCHEN (2), GARDEN"]
    assert characters["DORA"] == []
    assert locations["KITCHEN"] == ["Who is here: ANNA (2), BEN, CARL"]


def test_type_and_language_are_set_and_changed(app: QApplication) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    panel.create_screenplay("x", "DOCUMENTARY", None, "hu")
    wait(app, lambda: panel.doc is not None)
    assert panel.doc is not None and (panel.doc["profile"], panel.doc["language"]) == ("DOCUMENTARY", "hu")
    panel.change_settings("GAME_STORY", "")
    wait(app, lambda: panel.head == 2 and panel.doc is not None and panel.doc["profile"] == "GAME_STORY")
    assert panel.doc is not None and "language" not in panel.doc and host.errors == []


def test_story_development_is_saved_as_a_revision(app: QApplication) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    panel.create_screenplay("x", "OTHER")
    wait(app, lambda: panel.doc is not None)
    tab = panel.development
    assert not tab.dirty and not tab.save_button.isEnabled()
    tab.prose["logline"].setPlainText("Egy sor.")
    tab.add()
    tab.title.setText("Első felvonás")
    tab.title.textEdited.emit("Első felvonás")
    assert tab.dirty and tab.save_button.isEnabled() and not panel.history_button.isEnabled()
    tab.save()
    wait(app, lambda: panel.head == 2)
    assert not tab.dirty
    assert panel.doc is not None
    assert panel.doc["development"]["notes"] == [{"kind": "ACT", "title": "Első felvonás", "text": ""}]

    panel.open("x")
    wait(app, lambda: panel.doc is not None and panel.head == 2)
    assert tab.prose["logline"].toPlainText() == "Egy sor." and tab.list.count() == 1
    assert not tab.dirty and host.errors == []


def test_an_exported_json_document_imports_as_a_new_screenplay(app: QApplication, tmp_path: Any) -> None:
    panel = ScreenplayPanel(Host())
    source = tmp_path / "in.fountain"
    source.write_text("INT. KONYHA - NAP\n\nANNA\nSzia.\n", encoding="utf-8")
    panel.create_screenplay("Eredeti", "SHORT", source)
    wait(app, lambda: panel.doc is not None)
    assert panel.doc is not None
    original = panel.doc
    exported = tmp_path / "out.json"
    panel.export_to(str(exported), "json")
    wait(app, exported.exists)

    panel.create_screenplay("Masolat", "FEATURE", exported)
    wait(app, lambda: panel.story == "Masolat" and panel.doc is not None)
    assert panel.doc == {**original, "story_id": "Masolat"}


def test_a_cast_only_screenplay_gets_its_main_branch_on_the_first_save(app: QApplication) -> None:
    host = Host()
    host.engine.stories["Cast"] = {}
    panel = ScreenplayPanel(host)
    panel.open("Cast")
    wait(app, lambda: panel.doc is not None)
    assert (panel.branch, panel.head) == ("main", 0)
    assert panel.editor.isEnabled() and not panel.history_button.isEnabled() and not panel.settings_button.isEnabled()

    panel.editor.setPlainText("INT. KONYHA - NAP\n\nCsend.\n")
    panel.save()
    wait(app, lambda: panel.head == 1 and panel.branches.count() == 1)
    wait(app, panel.history_button.isEnabled)
    assert list(host.engine.stories["Cast"]) == ["main"]
    assert panel.doc is not None and len(panel.doc["scenes"]) == 1
    assert not host.errors


def test_shots_and_frames_are_edited_and_saved(app: QApplication, tmp_path: Any) -> None:
    host = Host()
    panel = ScreenplayPanel(host)
    source = tmp_path / "in.fountain"
    source.write_text("INT. KONYHA - NAP\n\nÉVA\nSzia.\n", encoding="utf-8")
    panel.create_screenplay("s", "FEATURE", source)
    wait(app, lambda: panel.scenes.table.rowCount() == 1)

    def dialog() -> StoryboardDialog:
        assert panel.doc is not None
        return StoryboardDialog(panel, panel.doc["scenes"][0], panel.scenes._rows[0])

    first = dialog()
    assert not first.form.isEnabled()
    first.shots.add()
    first.name.setText("nyitó")
    first.framing.setCurrentIndex(first.framing.findData("CLOSE_UP"))
    first.movement.setCurrentIndex(first.movement.findData("DOLLY_IN"))
    first.lens.setValue(50)
    first.duration.setValue(2.5)
    first.characters.item(0).setCheckState(Qt.CheckState.Checked)
    first.location.setCurrentIndex(1)
    first.frames.add()
    first.description.setText("ablak")
    first.frames.add()
    first.description.setText("asztal")
    first.frames.move_by(-1)
    first.shots.add()
    first.name.setText("második")
    first.shots.move_by(-1)

    head = panel.head
    panel.set_shots(panel.scenes._rows[0]["id"], first.result_shots())
    wait(app, lambda: panel.head == head + 1 and panel.doc is not None and "shots" in panel.doc["scenes"][0])
    assert panel.doc is not None
    second, opening = panel.doc["scenes"][0]["shots"]
    assert (second["name"], opening["name"]) == ("második", "nyitó")
    assert opening["framing"] == "CLOSE_UP" and opening["movement"] == "DOLLY_IN" and opening["lens_mm"] == 50
    assert opening["duration"] == 2500 * 254_016_000
    assert opening["characters"] == ["C:ÉVA"] and opening["location"] == "L:KONYHA"
    assert [f["description"] for f in opening["frames"]] == ["asztal", "ablak"]

    again = dialog()
    again.shots.list.setCurrentRow(1)
    assert again.name.text() == "nyitó" and again.duration.value() == 2.5
    again.shots.list.setCurrentRow(0)
    again.shots.remove()
    head = panel.head
    panel.set_shots(panel.scenes._rows[0]["id"], again.result_shots())
    wait(app, lambda: panel.head == head + 1 and panel.doc is not None and len(panel.doc["scenes"][0]["shots"]) == 1)
    assert panel.doc["scenes"][0]["shots"][0]["id"] == opening["id"]
    assert not panel.dirty and host.errors == []
