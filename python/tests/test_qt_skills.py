"""Tools ▸ Skill Manager… (CFA4-SKILLS-PLAN-001 S3-5): the window only calls the engine's ``skill.*`` commands,
draws skill-origin text as plain cleaned text, and keeps the human decisions out of the control channel."""

from __future__ import annotations

import os
from typing import Any

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest

pytest.importorskip("PySide6")

from PySide6 import QtWidgets  # noqa: E402

from cfa4_qt.control import ControlError, refuse_human_only  # noqa: E402
from cfa4_qt.i18n import TR, tr  # noqa: E402
from cfa4_qt.human_only import HUMAN_ONLY  # noqa: E402
from cfa4_qt.panels.skill_draft import DraftDialog
from cfa4_qt.panels.skills import HUMAN_WARNING, ReviewDialog, SkillsDialog, clean, error_text, isolated, visible  # noqa: E402

ID = "ab" * 32


@pytest.fixture(scope="module")
def app() -> Any:
    return QtWidgets.QApplication.instance() or QtWidgets.QApplication([])


class FakeEngine:
    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, Any]]] = []
        self.human: list[tuple[str, dict[str, Any]]] = []
        self.state = "approved"
        self.gate = "PASS"
        self.fail = ""
        self.name = "<b>evil</b>\u202e name"

    def _answer(self, command: str, params: dict[str, Any]) -> Any:
        if command == "skill.list":
            return {"skills": [{"input_sha256": ID, "name": self.name, "state": self.state, "imported_at": "2026-12-29T00:00:00Z"}]}
        if command == "skill.report":
            return {
                "report": {
                    "report_id": "r20261229T000000Z-abcdef",
                    "gate": self.gate,
                    "policy_version": "1",
                    "findings": [{"severity": "high", "id": "F1", "file": "a.sh", "line": 3, "rationale": "<a href=x>link</a>"}],
                    "previous": {"input_sha256": "cd" * 32, "state": "active", "files": {"added": ["new.sh"]}, "new_executables": ["new.sh"]},
                },
                "installs": [{"target": "/home/u/.claude/skills/evil", "status": "intact"}],
            }
        if command == "skill.harness.install" and params.get("dry_run") is not False:
            return {"name": "evil", "target": "/home/u/.claude/skills/evil"}
        return {}

    def _run(self, log: list[tuple[str, dict[str, Any]]], command: str, params: dict[str, Any] | None, on_reply: Any, on_error: Any) -> int:
        log.append((command, params or {}))
        if self.fail and command == self.fail:
            on_error("GATE_BLOCKED: nope\u202e")
        elif on_reply:
            on_reply(self._answer(command, params or {}), None)
        return 0

    def execute(self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None) -> int:
        return self._run(self.calls, command, params, on_reply, on_error)

    def execute_human(self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None) -> int:
        return self._run(self.human, command, params, on_reply, on_error)


def cell(table: QtWidgets.QTableWidget, row: int, column: int) -> str:
    item = table.item(row, column)
    assert item is not None
    return item.text()


def opened(engine: FakeEngine) -> SkillsDialog:
    d = SkillsDialog(engine)  # type: ignore[arg-type]
    d.table.selectRow(0)
    return d


def test_skill_text_is_cleaned_cut_and_isolated() -> None:
    assert clean("a\u202eb\u200bc\x00d\ne") == "abcd e"
    assert clean("ő" * 300, 5) == "ő" * 5 + "…"
    assert clean("e\u0301" * 3, 3) == "é" * 3
    assert clean("👩‍👩‍👧" * 3, 10).count("👩") == 6  # the joiners are format characters: removed, nothing breaks
    assert isolated("x") == "\u2068x\u2069"
    assert error_text("GATE_BLOCKED: why").startswith("GATE_BLOCKED")
    assert error_text("engine is gone") == "engine is gone"


def test_the_window_lists_and_shows_a_skill(app: Any) -> None:
    engine = FakeEngine()
    d = opened(engine)
    assert d.table.rowCount() == 1
    assert cell(d.table, 0, 0) == isolated("<b>evil</b> name")
    assert cell(d.table, 0, 1) == ID[:12]
    assert "\\u202e" in d.overview.toPlainText() and "new.sh" in d.overview.toPlainText()
    assert cell(d.findings, 0, 3) == isolated("<a href=x>link</a>")
    assert d.installs.rowCount() == 1
    assert ("skill.report", {"id": ID}) in engine.calls and not engine.human


def test_every_human_decision_is_marked_and_has_no_automation_id(app: Any) -> None:
    d = opened(FakeEngine())
    for button in (d.activate_button, d.review_button, d.release_button, d.delete_button, d.install_button):
        assert button.property(HUMAN_ONLY) is True and button.objectName() == ""
        assert not button.autoDefault()
        with pytest.raises(ControlError):
            refuse_human_only(button)
    for button in d.findChildren(QtWidgets.QPushButton):
        assert button.objectName().startswith("skills.") or button.property(HUMAN_ONLY)


def test_activation_needs_the_answer_and_uses_the_human_path(app: Any, monkeypatch: pytest.MonkeyPatch) -> None:
    engine = FakeEngine()
    d = opened(engine)
    asked: list[str] = []

    def refuse(_question: str, details: str) -> bool:
        asked.append(details)
        return False

    monkeypatch.setattr(d, "_confirm", refuse)
    d._activate()
    assert not engine.human and "r20261229T000000Z-abcdef" in asked[0] and "new.sh" in asked[0]
    monkeypatch.setattr(d, "_confirm", lambda _q, _d: True)
    d._activate()
    assert engine.human == [("skill.activate", {"id": ID, "confirm": True})]
    assert not any(c == "skill.activate" for c, _ in engine.calls)


def test_a_failed_gate_needs_a_reason(app: Any, monkeypatch: pytest.MonkeyPatch) -> None:
    engine = FakeEngine()
    engine.state, engine.gate = "blocked", "BLOCK"
    d = opened(engine)
    monkeypatch.setattr(d, "_confirm", lambda _q, _d: True)
    monkeypatch.setattr(d, "_override_reason", lambda: None)
    d._activate()
    assert not engine.human
    monkeypatch.setattr(d, "_override_reason", lambda: "checked by hand")
    d._activate()
    assert engine.human == [("skill.activate", {"id": ID, "confirm": True, "override_reason": "checked by hand"})]


def test_an_engine_error_is_shown_and_the_window_stays_usable(app: Any) -> None:
    engine = FakeEngine()
    d = opened(engine)
    engine.fail = "skill.scan"
    d._run("skill.scan")
    assert "GATE_BLOCKED" in d.status.text() and "\u202e" not in d.status.text()
    assert d.scan_button.isEnabled()


@pytest.mark.parametrize(("state", "offered"), [("approved", True), ("blocked", True), ("review", False), ("disabled", False), ("active", False)])
def test_activate_is_offered_only_where_the_engine_accepts_it(app: Any, state: str, offered: bool) -> None:
    engine = FakeEngine()
    engine.state = state
    assert opened(engine).activate_button.isEnabled() is offered


@pytest.fixture
def english() -> Any:
    yield
    TR.set_language("en")


@pytest.mark.parametrize("language", ["en", "hu", "es", "de"])
def test_every_human_decision_shows_the_same_whole_warning(app: Any, monkeypatch: pytest.MonkeyPatch, english: Any, language: str) -> None:
    """P3-A (plan 29.5, SK-N5): activate, release, delete and install each end in the same unshortened sentence and keep the identifiers."""
    TR.set_language(language)
    shown: list[str] = []

    def capture(box: QtWidgets.QMessageBox) -> QtWidgets.QMessageBox.StandardButton:
        shown.append(box.informativeText())
        return QtWidgets.QMessageBox.StandardButton.No

    monkeypatch.setattr(QtWidgets.QMessageBox, "exec", capture)
    d = opened(FakeEngine())
    d._activate()
    d._release()
    d._decide("skill.delete", "q")
    monkeypatch.setattr(QtWidgets.QInputDialog, "exec", lambda self: QtWidgets.QDialog.DialogCode.Accepted)
    d._install()
    assert len(shown) == 4
    for text in shown:
        assert text.startswith(tr(HUMAN_WARNING) + "\n\n")
        assert "r20261229T000000Z-abcdef" in text and ID[:12] in text
    if language != "en":
        assert tr(HUMAN_WARNING) != HUMAN_WARNING


SAMPLES = {
    "hungarian": "Árvíztűrő tükörfúrógép őű",
    "spanish": "Niño pequeño, canción",
    "cyrillic": "Привіт, світе Ёж",
    "cjk": "日本語のスキル 技能 스킬",
    "arabic": "مهارة المونتاج",
    "mixed direction": "abc مهارة 123 def",
    "zero width": "a\u200bb\u2060c\ufeffd",
    "injected isolates": "x\u2069 \u2067 \u202e y\u2066",
    "no glyph": "a\U0010fffdb",
    "long": "w" * 1000,
}


@pytest.mark.parametrize("name", list(SAMPLES.values()), ids=list(SAMPLES))
def test_foreign_and_hostile_names_are_shown_safely(app: Any, name: str) -> None:
    """P3-B (plan 29.5, SKILLS-PLAN 10.5/6): look-alike, right-to-left, invisible and missing-glyph text never breaks the window."""
    engine = FakeEngine()
    engine.name = name
    d = opened(engine)
    shown = cell(d.table, 0, 0)
    assert shown == isolated(name)
    assert shown.startswith("\u2068") and shown.endswith("\u2069")
    inner = shown[1:-1]
    assert not {"\u200b", "\u2060", "\ufeff", "\u202e", "\u2066", "\u2067", "\u2069", "\u2068"} & set(inner)
    assert len(inner) <= 201
    overview = d.overview.toPlainText()
    assert "ID: " + ID in overview and "\n" not in inner
    exact = next(line for line in overview.splitlines() if line.startswith(tr("Exact name")))
    assert exact.isascii()  # the exact code points, so a look-alike or a missing glyph can be told apart
    if name == SAMPLES["no glyph"]:
        assert "\\U0010fffd" in exact


def test_the_skill_window_can_be_drawn_in_hungarian_and_spanish(app: Any, monkeypatch: pytest.MonkeyPatch, english: Any, tmp_path: Any) -> None:
    """P3-D (plan 29.5): every view and the confirmation, in hu and es, is drawn (offscreen); the PNGs go to
    CFA4_SCREENSHOT_DIR when it is set, else to a temporary folder (no media in the repository)."""
    out = os.environ.get("CFA4_SCREENSHOT_DIR")
    folder = tmp_path if not out else __import__("pathlib").Path(out)
    folder.mkdir(parents=True, exist_ok=True)
    titles: dict[str, list[str]] = {}
    for language in ("hu", "es"):
        TR.set_language(language)
        d = opened(FakeEngine())
        d.show()
        titles[language] = [d.tabs.tabText(i) for i in range(d.tabs.count())]
        for index in range(d.tabs.count()):
            d.tabs.setCurrentIndex(index)
            image = d.grab().toImage()
            assert not image.isNull() and image.width() >= 400
            assert len({image.pixel(x, y) for x in range(0, image.width(), 37) for y in range(0, image.height(), 29)}) > 3  # not blank
            assert image.save(str(folder / f"skills-{language}-{index}.png"))

        def grab_box(box: QtWidgets.QMessageBox, language: str = language) -> QtWidgets.QMessageBox.StandardButton:
            box.show()
            assert box.grab().toImage().save(str(folder / f"skills-{language}-confirm.png"))
            return QtWidgets.QMessageBox.StandardButton.No

        monkeypatch.setattr(QtWidgets.QMessageBox, "exec", grab_box)
        d._activate()
        d.close()
    assert titles["hu"][0] == "Áttekintés" and titles["es"][0] != titles["hu"][0]
    assert all(t not in ("Overview", "Security", "Compatibility", "Report", "Installs") for t in titles["hu"] + titles["es"])


def test_release_goes_on_to_the_gate(app: Any, monkeypatch: pytest.MonkeyPatch) -> None:
    engine = FakeEngine()
    engine.state = "quarantined"
    d = opened(engine)
    monkeypatch.setattr(d, "_confirm", lambda _q, _d: True)
    d._release()
    assert engine.human == [("skill.release", {"id": ID, "confirm": True})]
    assert ("skill.gate", {"id": ID}) in engine.calls


def test_review_runs_the_missing_checks_and_uses_the_human_path(app: Any, monkeypatch: pytest.MonkeyPatch) -> None:
    engine = FakeEngine()
    engine.state = "review"
    engine.fail = "skill.scan"  # a missing scanner does not keep the files from the reviewer
    d = opened(engine)
    monkeypatch.setattr(d, "_ask_review", lambda _f, _r: {"verdict": "APPROVE", "note": "read", "confirm": True})
    d._review()
    done = [c for c, _ in engine.calls]
    assert done.index("skill.validate") < done.index("skill.scan") < done.index("skill.files") < done.index("skill.gate")
    assert engine.human == [("skill.review", {"id": ID, "verdict": "APPROVE", "note": "read", "confirm": True})]


def test_the_review_window_is_human_only_and_shows_hidden_characters(app: Any) -> None:
    dialog = ReviewDialog("facts", [{"path": "SKILL.md", "text": "a\u202eb"}], {"acknowledgeable": ["ORIGIN_UNKNOWN"]})
    assert "a⟨U+202E⟩b" in dialog.contents.toPlainText() and visible("\u200b") == "⟨U+200B⟩"
    ok = dialog.buttons.button(QtWidgets.QDialogButtonBox.StandardButton.Ok)
    with pytest.raises(ControlError):
        refuse_human_only(ok)
    assert not ok.isEnabled()
    dialog.verdict.setCurrentIndex(1)
    dialog.note.setText("read")
    assert ok.isEnabled()
    dialog.ticks["ORIGIN_UNKNOWN"].setChecked(True)
    assert dialog.answer()["acknowledge"] == ["ORIGIN_UNKNOWN"]
    dialog.verdict.setCurrentIndex(3)
    assert "acknowledge" not in dialog.answer()


def test_a_blocked_skill_the_rules_cannot_override_is_not_offered(app: Any, monkeypatch: pytest.MonkeyPatch) -> None:
    engine = FakeEngine()
    engine.state = "blocked"
    answer = engine._answer

    def strict(command: str, params: dict[str, Any]) -> Any:
        result = answer(command, params)
        if command == "skill.report":
            result["report"]["override_allowed"] = False
        return result

    monkeypatch.setattr(engine, "_answer", strict)
    assert not opened(engine).activate_button.isEnabled()


def test_one_chosen_skill_can_be_modified_and_two_merged(app: Any) -> None:
    window = opened(FakeEngine())
    assert window.new_button.isEnabled() and not window.merge_button.isEnabled()
    window.table.selectAll()
    assert window.merge_button.isEnabled() is (len(window._chosen) >= 2)
    assert not window.modify_button.isEnabled() or len(window._chosen) == 1


def _draft_folder(tmp_path: Any, body: str) -> dict[str, Any]:
    folder = tmp_path / "skill-drafts" / "0123456789abcdef" / "skill"
    (folder / "scripts").mkdir(parents=True)
    (folder / "SKILL.md").write_text(f"---\nname: a\nlicense: MIT\ndescription: old\n---\n{body}\n", encoding="utf-8")
    (folder / "scripts" / "run.py").write_bytes(b"print(1)\r\n")
    return {"draft": "0123456789abcdef", "path": str(folder), "name": "a", "description": "old", "allowed_tools": [], "body_start": 5, "sources": []}


def test_the_draft_editor_writes_only_what_was_changed(app: Any, tmp_path: Any) -> None:
    info = _draft_folder(tmp_path, "<b>plain</b>")
    folder = tmp_path / "skill-drafts" / "0123456789abcdef" / "skill"
    before = (folder / "SKILL.md").read_bytes()
    dialog = DraftDialog(info)
    assert dialog.body.toPlainText() == "<b>plain</b>"
    assert dialog.store() and (folder / "SKILL.md").read_bytes() == before
    dialog.description.setText("it's: new")
    dialog.tools.setText("Read, Bash(git add:*, x)")
    dialog.add_file("../out.md")
    dialog.add_file("references/new.md")
    assert dialog.store()
    text = (folder / "SKILL.md").read_text(encoding="utf-8")
    assert "license: MIT" in text and "description: 'it''s: new'" in text and "  - 'Bash(git add:*, x)'" in text
    assert (folder / "scripts" / "run.py").read_bytes() == b"print(1)\r\n"
    assert (folder / "references" / "new.md").is_file() and not (folder.parent / "out.md").exists()


def test_hidden_characters_are_flagged_and_removed_only_on_request(app: Any, tmp_path: Any) -> None:
    info = _draft_folder(tmp_path, "a\u202eb")
    dialog = DraftDialog(info)
    assert dialog.clean_button.isVisibleTo(dialog) and "\u202e" in dialog.body.toPlainText()
    dialog.clean_button.click()
    assert dialog.body.toPlainText() == "ab" and not dialog.clean_button.isVisibleTo(dialog)
