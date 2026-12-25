"""Tools ▸ Feature Selector… (CFA4-MODEL-MANAGER-001 13.3 point 7, AC-37): the dialog shows the
engine's ``ai.route.*`` answers and only calls those and ``models.catalog.list``."""

from __future__ import annotations

import os
from typing import Any

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest

pytest.importorskip("PySide6")

from PySide6 import QtWidgets  # noqa: E402

from cfa4_qt.route_dialog import FeatureSelectorDialog, code_text, open_feature_selector  # noqa: E402


@pytest.fixture(scope="module")
def app() -> Any:
    return QtWidgets.QApplication.instance() or QtWidgets.QApplication([])


def candidate(name: str, code: str, detail: str = "") -> dict[str, Any]:
    c: dict[str, Any] = {"implementation": name, "version": "1.0", "code": code, "wouldRun": code == "runnable"}
    if detail:
        c["detail"] = detail
    return c


class FakeEngine:
    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, Any]]] = []
        self.installed: list[dict[str, Any]] = [
            {"capability": "AU-010", "implementation": "piper", "name": "Speech"},
            {"capability": "AU-010", "implementation": "other", "name": "Speech"},
            {"capability": "AU-024", "implementation": "clean", "name": None},
        ]
        self.skipped: list[dict[str, Any]] = []
        self.pinned: str | None = None
        self.hold: list[Any] = []
        self.holding = False

    def record(self, capability: str) -> dict[str, Any]:
        if capability == "AU-010":
            rows = [candidate("piper", "runnable"), candidate("other", "model_missing", "model.onnx: no file")]
            return {"capability": capability, "pinned": self.pinned, "chosen": "piper", "candidates": rows}
        rows = [candidate("clean", "does_not_fit")]
        return {"capability": capability, "pinned": None, "chosen": None, "candidates": rows}

    def execute(
        self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None
    ) -> int:
        p = params or {}
        self.calls.append((command, p))
        reply: Any = {}
        if command == "models.catalog.list":
            reply = {"installed": self.installed, "skippedManifests": self.skipped}
        elif command == "ai.route.explain":
            if p.get("language") == "!":
                on_error("bad language")
                return 0
            reply = self.record(p["capability"])
            if self.holding:
                self.hold.append(lambda r=reply: on_reply(r, None))
                return 0
        elif command == "ai.route.prefer":
            self.pinned = None if p.get("exclude") else p["implementation"]
        if on_reply:
            on_reply(reply, None)
        return 0


class FakeWindow(QtWidgets.QMainWindow):
    def __init__(self) -> None:
        super().__init__()
        self.engine = FakeEngine()


def dialog(app: Any) -> FeatureSelectorDialog:
    w = FakeWindow()
    d = FeatureSelectorDialog(w, w)
    d.refresh()
    return d


def test_features_are_listed_once_with_every_candidate_and_its_reason(app: Any) -> None:
    d = dialog(app)
    assert d.ui_state()["features"] == ["AU-010", "AU-024"]
    assert d.candidates.count() == 2
    assert "piper" in d.candidates.item(0).text() and code_text("runnable") in d.candidates.item(0).text()
    assert code_text("model_missing") in d.candidates.item(1).text()
    assert "model.onnx: no file" in d.candidates.item(1).text()
    assert "piper" in d.verdict.text()


def test_a_feature_nothing_can_serve_stays_and_says_why(app: Any) -> None:
    d = dialog(app)
    d.set_ui_state({"capability": "AU-024"})
    assert d.ui_state()["chosen"] is None
    assert code_text("does_not_fit") in d.candidates.item(0).text()
    assert d.verdict.text()


def test_pin_exclude_and_clear_go_to_the_engine_and_the_list_is_asked_again(app: Any) -> None:
    d = dialog(app)
    engine = d.engine
    d.set_ui_state({"implementation": "other"})
    d.pin.click()
    assert ("ai.route.prefer", {"capability": "AU-010", "implementation": "other", "exclude": False}) in engine.calls
    assert engine.calls[-1][0] == "ai.route.explain"
    assert d.ui_state()["pinned"] == "other"
    assert d.implementation() == "other"  # the row stays selected
    d.exclude.click()
    assert ("ai.route.prefer", {"capability": "AU-010", "implementation": "other", "exclude": True}) in engine.calls
    d.clear.click()
    assert ("ai.route.prefer", {"capability": "AU-010", "implementation": None}) in engine.calls


def test_the_language_is_sent_and_an_error_empties_the_list(app: Any) -> None:
    d = dialog(app)
    d.set_ui_state({"language": "hu-HU"})
    assert d.engine.calls[-1] == ("ai.route.explain", {"capability": "AU-010", "language": "hu-HU"})
    d.set_ui_state({"language": "!"})
    assert d.status.text() == "bad language"
    assert d.candidates.count() == 0 and not d.pin.isEnabled() and not d.exclude.isEnabled()


def test_a_late_answer_for_another_feature_is_dropped(app: Any) -> None:
    d = dialog(app)
    d.engine.holding = True
    d.set_ui_state({"capability": "AU-024"})
    d.set_ui_state({"capability": "AU-010"})
    old, new = d.engine.hold
    new()
    old()
    assert d.ui_state()["chosen"] == "piper"


def test_nothing_installed_is_said_and_nothing_is_asked(app: Any) -> None:
    w = FakeWindow()
    w.engine.installed = []
    w.engine.skipped = [{"file": "/x/bad.toml", "reason": "too large"}]
    d = FeatureSelectorDialog(w, w)
    d.refresh()
    assert [c for c, _ in w.engine.calls] == ["models.catalog.list"]
    assert d.verdict.text() and not d.clear.isEnabled()
    assert "1" in d.skipped.text() and "/x/bad.toml" in d.skipped.toolTip()


def test_one_dialog_per_window(app: Any) -> None:
    w = FakeWindow()
    first = open_feature_selector(w)
    assert open_feature_selector(w) is first
    first.close()
