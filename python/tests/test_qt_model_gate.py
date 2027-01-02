"""The window that downloads and allows a built-in model (CFA4-MODEL-MANAGER-001 1.6, 16.2/4-5)."""

from __future__ import annotations

import os
from typing import Any

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest

pytest.importorskip("PySide6")

from PySide6 import QtWidgets  # noqa: E402

from cfa4_qt.human_only import HUMAN_ONLY  # noqa: E402
from cfa4_qt.model_dialog import ModelManagerDialog  # noqa: E402
from cfa4_qt.model_gate_dialog import ModelGateDialog, find_entry  # noqa: E402
from cfa4_qt.panels.text import TextPanel  # noqa: E402


@pytest.fixture(scope="module")
def app() -> Any:
    return QtWidgets.QApplication.instance() or QtWidgets.QApplication([])


class FakeEngine:
    running = True

    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, Any]]] = []
        self.human: list[tuple[str, dict[str, Any]]] = []
        self.entry: dict[str, Any] = {
            "id": "whisper-base.en",
            "name": "Whisper base.en",
            "module": "transcript.generate",
            "selected": True,
            "size": 290_000_000,
            "license": "MIT",
            "licenseUrl": "https://example.invalid/licence",
            "source": "https://example.invalid/model",
            "record": {"id": "openai/whisper-base.en"},
            "installed": False,
            "accepted": False,
            "approved": False,
            "available": True,
            "download": {"command": "transcript.downloadModel", "params": {"model": "base.en"}},
        }
        self.polls = 0

    def execute(
        self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None
    ) -> int:
        self.calls.append((command, params or {}))
        reply: Any = {}
        if command == "models.builtin.list":
            reply = {"entries": [dict(self.entry)]}
        elif command == "transcript.downloadModel":
            reply = {"job": 3}
        elif command == "jobs.list":
            self.polls += 1
            done = self.polls >= 2
            if done:
                self.entry["installed"] = True
            reply = [{"id": 3, "done": 1, "total": 2, "finished": done, "result": {"path": "x"} if done else None}]
        if on_reply:
            on_reply(reply, None)
        return 0

    call = execute

    def execute_human(
        self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None
    ) -> int:
        self.human.append((command, params or {}))
        self.entry["accepted" if command == "models.license.accept" else "approved"] = command != "models.run.revoke"
        if on_reply:
            on_reply({}, None)
        return 0


def test_accept_download_and_allow_are_the_users_steps(app: Any) -> None:
    engine = FakeEngine()
    d = ModelGateDialog(engine, "transcript.generate")
    assert "Whisper base.en" in d.info.text() and "290 MB" in d.info.text()
    assert d.action.property(HUMAN_ONLY) is True and not d.action.objectName()
    d.action.click()
    assert [c for c, _ in engine.human] == ["models.license.accept"]
    assert ("transcript.downloadModel", {"model": "base.en"}) in engine.calls
    assert d.close_button.text() == "Cancel"
    d._poll_job()
    d._poll_job()
    assert d.close_button.text() == "Close" and d.action.text() == "Allow it to run"
    d.action.click()
    assert engine.human[-1] == ("models.run.approve", {"record": engine.entry["record"], "module": "transcript.generate"})
    assert not d.action.isVisibleTo(d)
    d.deleteLater()


def test_closing_the_window_cancels_the_download(app: Any) -> None:
    engine = FakeEngine()
    d = ModelGateDialog(engine, "transcript.generate")
    d.action.click()
    d.reject()
    assert engine.calls[-1] == ("jobs.cancel", {"job": 3})
    d.deleteLater()


def test_the_entry_of_the_chosen_size(app: Any) -> None:
    reply = {"entries": [{"module": "m", "id": "a", "selected": False}, {"module": "m", "id": "b", "selected": True}]}
    assert find_entry(reply, "m") == reply["entries"][1]
    assert find_entry(reply, "m", "a") == reply["entries"][0]
    assert find_entry(None, "m") is None and find_entry({"entries": 5}, "m") is None


def test_transcribe_opens_the_window_until_the_model_is_there(app: Any) -> None:
    engine = FakeEngine()
    panel = TextPanel(engine)
    panel.speech = True
    sent: list[str] = []
    panel.command.connect(lambda c, _p: sent.append(c))
    panel.transcribe()
    assert sent == [] and panel.gate is not None and panel.gate.module == "transcript.generate"
    panel.gate.reject()
    engine.entry["installed"] = True
    engine.entry["accepted"] = True
    panel.transcribe()
    assert sent == [], "downloaded but not yet allowed"
    panel.gate.reject()
    engine.entry["approved"] = True
    panel.transcribe()
    assert sent == ["transcript.generate"]
    panel.deleteLater()


def test_the_model_manager_lists_built_in_models_and_withdraws_permission(app: Any) -> None:
    engine = FakeEngine()
    engine.entry.update(installed=True, accepted=True, approved=True)
    win = QtWidgets.QMainWindow()
    win.engine = engine  # type: ignore[attr-defined]
    d = ModelManagerDialog(win, win)
    d.run_builtin()
    assert "Allowed to run" in d.builtin_list.item(0).text()
    d.builtin_list.setCurrentRow(0)
    assert d.builtin_revoke.property(HUMAN_ONLY) is True and not d.builtin_revoke.objectName()
    d.builtin_revoke.click()
    assert engine.human[-1][0] == "models.run.revoke"
    assert "Not allowed to run" in d.builtin_list.item(0).text()
    d.deleteLater()
    win.deleteLater()
