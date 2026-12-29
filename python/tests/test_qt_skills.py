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
from cfa4_qt.human_only import HUMAN_ONLY  # noqa: E402
from cfa4_qt.panels.skills import SkillsDialog, clean, error_text, isolated  # noqa: E402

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

    def _answer(self, command: str, params: dict[str, Any]) -> Any:
        if command == "skill.list":
            return {"skills": [{"input_sha256": ID, "name": "<b>evil</b>\u202e name", "state": self.state, "imported_at": "2026-12-29T00:00:00Z"}]}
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
    for button in (d.activate_button, d.release_button, d.delete_button, d.install_button):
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
