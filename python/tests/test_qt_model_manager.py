"""Tools ▸ Model Manager… (MM-UI, plan CFA4-MODEL-MANAGER-001): the dialog only calls the engine's
``models.*`` commands. A fake engine checks the requests, a real engine the whole path."""

from __future__ import annotations

import os
from pathlib import Path
from typing import Any

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest

pytest.importorskip("PySide6")

from PySide6 import QtCore, QtWidgets  # noqa: E402
from PySide6.QtTest import QTest  # noqa: E402

from cfa4_qt.control import ControlError, refuse_human_only  # noqa: E402
from cfa4_qt.human_only import HUMAN_ONLY  # noqa: E402
from cfa4_qt.model_dialog import ModelManagerDialog, lineage_text, open_model_manager, verdict_text  # noqa: E402


@pytest.fixture(scope="module")
def app() -> Any:
    return QtWidgets.QApplication.instance() or QtWidgets.QApplication([])


class FakeEngine:
    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, Any]]] = []
        self.stores: list[dict[str, Any]] = []
        self.installed: dict[str, Any] = {"database": False, "models": []}
        self.resources: Any = {}
        self.history: dict[str, Any] = {"database": False, "events": []}
        self.settings: dict[str, Any] = {"stores": [], "acceptances": [], "choices": []}
        self.pending: list[dict[str, Any]] = []
        self.human: list[tuple[str, dict[str, Any]]] = []

    def execute_human(
        self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None
    ) -> int:
        self.human.append((command, params or {}))
        self.pending = []
        if on_reply:
            on_reply({}, None)
        return 0

    def execute(
        self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None
    ) -> int:
        self.calls.append((command, params or {}))
        reply: Any = {}
        if command == "models.stores":
            reply = {"stores": self.stores, "chosen": bool(self.stores), "suggested": "/home/u/.local/share/cfa4"}
        elif command == "models.chooseStore":
            self.stores.append({"index": len(self.stores), "root": (params or {})["path"], "freeBytes": 5 * 1024**3})
        elif command == "models.license.pending":
            reply = {"entries": self.pending}
        elif command == "models.installed":
            reply = self.installed
        elif command == "models.resources":
            reply = self.resources
        elif command == "models.history":
            reply = self.history
        elif command == "models.settings":
            reply = self.settings
        elif command == "models.fit":
            if (params or {}).get("model") == "bad":
                if on_error:
                    on_error("bad model")
                return 0
            reply = {
                "verdict": {
                    "Fit": {
                        "fit": "Good",
                        "mode": "Gpu",
                        "best_quant": "Q4",
                        "est_tokens_per_s": 31.04,
                        "memory_required_gb": 7.2,
                    }
                }
            }
        if on_reply:
            on_reply(reply, None)
        return 0


class FakeWindow(QtWidgets.QMainWindow):
    def __init__(self) -> None:
        super().__init__()
        self.engine = FakeEngine()


def test_no_store_is_said_plainly_and_only_suggested(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    assert d.stores.count() == 0
    assert "refused" in d.suggestion.text() and "/home/u/.local/share/cfa4" in d.suggestion.text()
    assert not any(c[0] == "models.chooseStore" for c in w.engine.calls)  # nothing is chosen by itself


def test_choose_store_then_it_is_listed(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    d.set_ui_state({"path": "/data/models"})
    d.run_choose()
    assert ("models.chooseStore", {"path": "/data/models"}) in w.engine.calls
    assert d.stores.count() == 1 and "/data/models" in d.stores.item(0).text()
    assert d.suggestion.text() == ""
    assert d.ui_state()["stores"] == ["/data/models"]


def test_empty_inputs_send_nothing(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    n = len(w.engine.calls)
    d.run_choose()
    d.run_move()
    d.run_fit()
    assert len(w.engine.calls) == n


def test_move_is_an_explicit_request(app: Any) -> None:
    w = FakeWindow()
    w.engine.stores = [{"index": 0, "root": "/a"}, {"index": 1, "root": "/b"}]
    d = ModelManagerDialog(w, w)
    d.set_ui_state({"hash": "a" * 64, "from": 0, "to": 1})
    d.run_move()
    assert ("models.moveModel", {"hash": "a" * 64, "from": 0, "to": 1}) in w.engine.calls


def test_fit_sends_hardware_and_shows_the_verdict(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    d.set_ui_state({"model": "llama", "ramGb": 32, "vramGb": 0, "cpuCores": 16})
    d.run_fit()
    assert ("models.fit", {"model": "llama", "ramGb": 32.0, "cpuCores": 16}) in w.engine.calls  # no GPU: no vramGb
    assert "Good" in d.verdict.text() and "31.0" in d.verdict.text()
    d.set_ui_state({"model": "bad"})
    d.run_fit()
    assert d.status.text() == "bad model"


def test_verdict_text_handles_every_shape(app: Any) -> None:
    assert "Not applicable" in verdict_text("NotApplicable")
    assert "Unknown" in verdict_text("Unknown")
    assert "Unknown" in verdict_text(None) and "Unknown" in verdict_text({"Fit": 3})


def test_one_dialog_per_window(app: Any) -> None:
    w = FakeWindow()
    assert open_model_manager(w) is open_model_manager(w)


def test_ui_state_round_trip(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    d.set_ui_state({"ramGb": 64, "cpuCores": 24, "model": "x"})
    s = d.ui_state()
    assert s["ramGb"] == 64.0 and s["cpuCores"] == 24 and s["model"] == "x"
    assert Path("python/cfa4_qt/model_dialog.py").read_text().count('setObjectName("modelManager.') >= 10


def test_the_tabs_keep_catalog_downloads_installed_history_compatibility_storage_and_settings_apart(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    assert d.tabs.count() == 7
    storage = d.tabs.widget(5)
    assert storage is not None
    assert storage.findChild(QtWidgets.QListWidget, "modelManager.stores") is d.stores


def test_catalog_import_asks_the_engine_and_lists_without_installing(app: Any) -> None:
    w = FakeWindow()
    seen: list[tuple[str, dict[str, Any]]] = []
    real = w.engine.execute

    def execute(command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None) -> int:
        if command == "models.catalog.import":
            seen.append((command, params or {}))
            on_reply({"entries": 2, "persisted": False, "note": "kept in memory"}, None)
            return 0
        if command == "models.catalog.list":
            seen.append((command, params or {}))
            on_reply(
                {
                    "imported": True,
                    "total": 2,
                    "entries": [
                        {"upstreamId": "a/one", "name": "One", "license": {"id": "apache-2.0"}, "stale": False},
                        {"upstreamId": "a/two", "name": "Two", "license": None, "stale": True},
                    ],
                },
                None,
            )
            return 0
        return real(command, params, on_reply, on_error)

    w.engine.execute = execute  # type: ignore[method-assign]
    d = ModelManagerDialog(w, w)
    d.run_catalog_import()  # empty path: nothing is sent
    assert not seen
    d.set_ui_state({"catalogPath": "/tmp/s.json", "catalogSearch": "o"})
    d.run_catalog_import()
    assert seen[0] == ("models.catalog.import", {"path": "/tmp/s.json"})
    assert seen[1] == ("models.catalog.list", {"text": "o"})
    assert d.catalog_list.count() == 2
    assert "apache-2.0" in d.catalog_list.item(0).text()
    assert "[?]" in d.catalog_list.item(1).text() and "\u26a0" in d.catalog_list.item(1).text()
    assert d.ui_state()["catalog"] == ["a/one", "a/two"]
    assert "kept in memory" in d.status.text()
    assert not any(c[0] in ("models.download", "models.install") for c in w.engine.calls)


def test_catalog_before_any_import_says_so(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    d._got_catalog({"imported": False, "entries": []}, None)
    assert d.catalog_list.count() == 0 and "No catalog" in d.catalog_info.text()


def test_downloads_tab_lists_download_jobs_and_cancels_only_a_running_one(app: Any) -> None:
    w = FakeWindow()
    jobs: list[dict[str, Any]] = [
        {"id": 3, "label": "Download model a/one", "progress": 0.5, "finished": False, "result": None},
        {"id": 4, "label": "Download model a/two", "progress": 1.0, "finished": True, "result": {"path": ""}},
        {
            "id": 5,
            "label": "Download model a/three",
            "progress": 0.2,
            "finished": True,
            "result": {"error": "cancelled"},
        },
        {
            "id": 6,
            "label": "Download model a/four",
            "progress": 0.0,
            "finished": True,
            "result": {"error": "no source"},
        },
        {"id": 9, "label": "Export movie", "progress": 0.1, "finished": False, "result": None},
    ]
    sent: list[tuple[str, dict[str, Any]]] = []
    real = w.engine.execute

    def execute(command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None) -> int:
        if command == "jobs.list":
            on_reply(jobs, None)
            return 0
        if command == "jobs.cancel":
            sent.append((command, params or {}))
            on_reply({}, None)
            return 0
        return real(command, params, on_reply, on_error)

    w.engine.execute = execute  # type: ignore[method-assign]
    d = ModelManagerDialog(w, w)
    assert d.ui_state()["downloads"] == ["a/one", "a/two", "a/three", "a/four"]  # the export job is not a download
    assert d.download_list.count() == 4 and "50%" in d.download_list.item(0).text()
    d.download_list.setCurrentRow(1)
    d.run_download_cancel()  # finished: nothing is sent
    assert not sent
    d.download_list.setCurrentRow(0)
    d.run_download_cancel()
    assert sent == [("jobs.cancel", {"job": 3})]


def test_installed_models_are_listed_and_fill_the_move_form(app: Any) -> None:
    w = FakeWindow()
    w.engine.stores = [{"index": 0, "root": "/a"}, {"index": 1, "root": "/b"}]
    w.engine.installed = {
        "database": True,
        "models": [
            {
                "id": "openai/whisper-tiny",
                "state": "quarantined",
                "files": [{"sha256": "c" * 64, "fileName": "w.bin", "sizeBytes": 1024**3, "stores": ["/b"]}],
            }
        ],
    }
    d = ModelManagerDialog(w, w)
    assert d.installed_list.count() == 1
    line = d.installed_list.item(0).text()
    assert "openai/whisper-tiny" in line and "1.0 GB" in line and "Quarantined" in line and "/b" in line
    d.installed_list.setCurrentRow(0)
    assert d.model_hash.text() == "c" * 64 and d.source.currentData() == 1
    assert d.ui_state()["installed"] == ["openai/whisper-tiny"]
    assert not any(c[0] == "models.moveModel" for c in w.engine.calls)


def test_installed_without_database_says_so(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    assert d.installed_list.count() == 0 and "PostgreSQL" in d.installed_info.text()


def test_verdict_text_without_a_speed() -> None:
    text = verdict_text({"Fit": {"fit": "Good", "mode": "Gpu", "est_tokens_per_s": None, "memory_required_gb": 3.0}})
    assert "?" in text
    assert "3.0" in text


def _resources(vram: Any = 16 * 1024**3, free: Any = 0, partial: bool = False) -> dict[str, Any]:
    gib = 1024**3
    return {
        "measured": {
            "devices": [
                {"id": "cpu", "kind": "Cpu", "model": "Ryzen", "available": True, "logicalThreads": 24,
                 "totalRamBytes": 64 * gib, "availableRamBytes": 32 * gib},
                {"id": "gpu0", "kind": "Gpu", "model": "A4000", "available": True, "dedicatedVramTotalBytes": vram,
                 "dedicatedVramAvailableBytes": free},
            ],
            "stores": [],
        },
        "derived": {"fit": {"ramGb": 64.0, "cpuCores": 24, "vramGb": 16.0 if vram else None}},
        "partial": partial,
        "errors": [],
    }


def test_resources_are_listed_and_fill_the_fit_form(app: Any) -> None:
    w = FakeWindow()
    w.engine.resources = _resources()
    d = ModelManagerDialog(w, w)
    lines = d.ui_state()["resources"]
    assert "24 threads" in lines[0] and "64.0 GB, 32.0 GB free" in lines[0]
    assert "16.0 GB, 0.0 GB free" in lines[1]  # a full card is not "unknown"
    assert (d.ram.value(), d.vram.value(), d.cores.value()) == (64.0, 16.0, 24)
    assert d.resources_note.text() == ""


def test_a_value_the_user_set_is_not_overwritten(app: Any) -> None:
    w = FakeWindow()
    w.engine.resources = _resources()
    d = ModelManagerDialog(w, w)
    d.set_ui_state({"vramGb": 0})
    d.run_resources()
    assert d.vram.value() == 0.0 and d.ram.value() == 64.0


def test_unmeasured_and_hostile_resources_stay_unknown(app: Any) -> None:
    w = FakeWindow()
    w.engine.resources = _resources(vram=None, free=None, partial=True)
    d = ModelManagerDialog(w, w)
    assert "GPU memory: unknown" in d.ui_state()["resources"][1]
    assert d.vram.value() == 12.0  # nothing measured: the form keeps its value
    assert "incomplete" in d.resources_note.text()
    d._got_resources({"measured": {"devices": [3, {"kind": "Cpu", "totalRamBytes": float("nan")}]},
                      "derived": {"fit": {"ramGb": float("inf"), "cpuCores": 10**400, "vramGb": True}}}, None)
    assert d.resources_list.count() == 1 and d.ram.value() == 64.0
    d._got_resources("nonsense", None)
    assert d.resources_list.count() == 0 and "No device" in d.resources_note.text()
    d._no_resources("unknown command")
    assert d.resources_note.text() == "unknown command"


def test_a_fully_read_machine_without_a_gpu_sets_gpu_memory_to_zero(app: Any) -> None:
    w = FakeWindow()
    reply = _resources(vram=None)
    del reply["measured"]["devices"][1]
    w.engine.resources = reply
    assert ModelManagerDialog(w, w).vram.value() == 0.0
    w.engine.resources = {**reply, "partial": True}
    assert ModelManagerDialog(w, w).vram.value() == 12.0  # an incomplete list proves nothing


def test_history_lists_the_state_changes_of_the_chosen_model(app: Any) -> None:
    w = FakeWindow()
    w.engine.installed = {
        "database": True,
        "models": [{"id": "a/b@v1", "family": "f", "revision": "v1", "state": "installed", "files": []}],
    }
    w.engine.history = {
        "database": True,
        "key": "a/b@v1",
        "events": [
            {"fromState": None, "toState": "discovered", "reason": "catalogue", "at": 1_800_000_000},
            {"fromState": "discovered", "toState": "installed", "reason": "imported", "at": 1_800_000_060},
        ],
    }
    d = ModelManagerDialog(w, w)
    d.run_installed()
    assert ("models.history", {"key": "a/b@v1"}) in w.engine.calls
    assert d.history_list.count() == 2
    assert d.history_list.item(1).text().endswith("imported")
    assert d.ui_state()["history"] == [">discovered", "discovered>installed"]
    assert d.history_info.text() == ""


def test_history_says_when_there_is_no_database_or_no_event(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    d._got_history({"database": False, "events": []}, None)
    assert "PostgreSQL" in d.history_info.text()
    d._got_history({"database": True, "events": []}, None)
    assert d.history_info.text() != "" and "PostgreSQL" not in d.history_info.text()


def test_settings_show_what_the_user_set_and_say_when_nothing_is(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    assert ("models.settings", {}) in w.engine.calls
    assert d.settings_list.count() == 0 and d.settings_info.text() != ""
    d._got_settings(
        {
            "stores": ["/m"],
            "acceptances": [{"model": "a/b", "scope": {"project": "p1"}}, {"model": "c/d", "scope": "everywhere"}],
            "choices": [{"capability": "transcript.generate", "model": "a/b", "revision": "v1"}],
            "runApprovals": [{"model": "a/b", "module": "transcript.generate"}],
        },
        None,
    )
    assert d.settings_list.count() == 5
    assert d.settings_info.text() == ""
    assert d.ui_state()["settings"][-2] == "transcript.generate: a/b v1"
    assert d.ui_state()["settings"][-1].endswith("a/b (transcript.generate)")


def test_a_waiting_licence_is_accepted_only_after_the_user_confirms(app: Any, monkeypatch: Any) -> None:
    w = FakeWindow()
    record = {
        "id": "test/model",
        "revision": "v1.0",
        "license": {"weights": "unknown", "dataset": "MIT", "code": "MIT", "dependencies": "MIT"},
        "source": {"url": "https://example.org/m"},
        "artifacts": [{"file_name": "model.onnx", "sha256": "a" * 64}],
    }
    w.engine.pending = [{"record": record, "project": "p1", "warnings": ["UnclearWeights"]}]
    d = ModelManagerDialog(w, w)
    d.run_licenses()
    assert d.license_list.count() == 1 and not d.license_accept.isEnabled()
    d.license_list.setCurrentRow(0)
    text = d.license_details.toPlainText()
    assert "test/model@v1.0" in text and "https://example.org/m" in text and "a" * 64 in text
    answers = [False, True]
    monkeypatch.setattr(d, "_confirm_license", lambda _title: answers.pop(0))
    d.license_accept.click()
    assert w.engine.human == []
    d.license_accept.click()
    assert w.engine.human == [("models.license.accept", {"record": record, "project": "p1"})]
    assert d.license_list.count() == 0 and not d.license_accept.isEnabled()


def test_the_accept_button_is_closed_to_automation(app: Any) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    assert d.license_accept.objectName() == ""
    with pytest.raises(ControlError, match="human only"):
        refuse_human_only(d.license_accept)
    box = QtWidgets.QWidget()
    box.setProperty(HUMAN_ONLY, True)
    with pytest.raises(ControlError, match="human only"):
        refuse_human_only(QtWidgets.QPushButton(box))
    refuse_human_only(d.download_refresh)


def test_import_form_sends_what_the_user_states_and_shows_the_outcome(app: Any) -> None:
    win = FakeWindow()
    win.engine.stores = [{"index": 0, "root": "/srv/models"}]
    jobs: list[dict[str, Any]] = []
    inner = win.engine.execute

    def execute(command: str, params: Any = None, on_reply: Any = None, on_error: Any = None) -> int:
        if command == "jobs.list":
            win.engine.calls.append((command, params or {}))
            on_reply(jobs, None)
            return 0
        if command == "models.import":
            win.engine.calls.append((command, params or {}))
            on_reply({"job": 7}, None)
            return 0
        return inner(command, params, on_reply, on_error)

    win.engine.execute = execute  # type: ignore[method-assign]
    d = ModelManagerDialog(win)
    assert d.import_form.isHidden()
    d.import_toggle.setChecked(True)
    assert not d.import_form.isHidden()

    d.run_import()  # nothing filled in: nothing is sent
    assert not [c for c in win.engine.calls if c[0] == "models.import"]
    d.import_path.setText("/home/u/m.safetensors")
    for key, value in (
        ("id", "test/local"),
        ("revision", "v1"),
        ("family", "test"),
        ("sourceUrl", "https://example.org/m"),
        ("capability", "audio.vad"),
    ):
        d.import_fields[key].setText(value)
    d.run_import()
    sent = next(p for c, p in win.engine.calls if c == "models.import")
    assert sent == {
        "path": "/home/u/m.safetensors",
        "store": 0,
        "id": "test/local",
        "revision": "v1",
        "family": "test",
        "sourceUrl": "https://example.org/m",
        "capability": "audio.vad",
    }
    assert not d.import_button.isEnabled()
    status = '{"model":"test/local","results":[{"status":"quarantined","detail":"bad tensor"}]}'
    jobs.append({"id": 7, "label": "Import model test/local", "finished": True, "result": {}, "status": status})
    d.run_downloads_refresh()
    assert "bad tensor" in d.import_result.text()
    assert d.import_button.isEnabled()
    d.close()


def test_a_model_folder_shows_what_would_be_imported(app: Any, tmp_path: Any) -> None:
    win = FakeWindow()
    inner = win.engine.execute

    def execute(command: str, params: Any = None, on_reply: Any = None, on_error: Any = None) -> int:
        if command == "models.package.preview":
            win.engine.calls.append((command, params or {}))
            seen = {
                "files": [{"path": "model.safetensors"}],
                "skipped": [{"path": "modeling.py", "reason": "code"}],
                "total_bytes": 1024**3,
            }
            on_reply(seen, None)
            return 0
        return inner(command, params, on_reply, on_error)

    win.engine.execute = execute  # type: ignore[method-assign]
    d = ModelManagerDialog(win)
    d.import_path.setText(str(tmp_path / "missing"))
    d.run_import_preview()  # not a folder: nothing is asked
    assert not [c for c in win.engine.calls if c[0] == "models.package.preview"]
    d.import_path.setText(str(tmp_path))
    d.run_import_preview()
    text = d.import_preview.text()
    assert "model.safetensors" in text and "modeling.py" in text and "1.00" in text
    d.close()


def test_delete_asks_first(app: Any, monkeypatch: pytest.MonkeyPatch) -> None:
    w = FakeWindow()
    d = ModelManagerDialog(w, w)
    d._got_installed({"database": True, "models": [{"id": "test/a", "files": [{"sha256": "a" * 64}]}]}, None)
    d.installed_list.setCurrentRow(0)
    assert d.installed_delete.property(HUMAN_ONLY) and not d.installed_delete.objectName()
    asked: list[tuple[str, list[str], list[str]]] = []
    answer = [False]

    def confirm(model: str, approvals: list[str], choices: list[str]) -> bool:
        asked.append((model, approvals, choices))
        return answer[0]

    monkeypatch.setattr(d, "_confirm_delete", confirm)
    inner = w.engine.execute

    def execute(command: str, params: Any = None, on_reply: Any = None, on_error: Any = None) -> int:
        if command == "models.removePlan":
            on_reply({"approvals": ["transcript.generate"], "choices": ["audio.transcribe"]}, None)
            return 0
        return inner(command, params, on_reply, on_error)

    w.engine.execute = execute  # type: ignore[method-assign]
    d.run_delete()
    assert asked == [("test/a", ["transcript.generate"], ["audio.transcribe"])]
    assert not any(c[0] == "models.remove" for c in w.engine.human)
    answer[0] = True
    d.run_delete()
    assert ("models.remove", {"key": "test/a"}) in w.engine.human
    assert not any(c[0] == "models.remove" for c in w.engine.calls)


def _installed(behaviour: str, source: str | None = "publisher") -> dict[str, Any]:
    model: dict[str, Any] = {"id": "org/m", "revision": "v1", "state": "installed", "behaviour": behaviour}
    if source:
        model["behaviourSource"] = source
        model["baseModel"] = "org/base"
    model["files"] = [{"sha256": "a" * 64, "fileName": "m.gguf", "sizeBytes": 1, "stores": []}]
    return {"database": True, "models": [model]}


# CFA4-LOCALLY-UNCENSORED-ADAPTATION-001 LU-AC-06: the label, its source and the warning; keyboard only.
def test_a_restricted_model_shows_its_label_and_is_chosen_from_the_keyboard(app: Any) -> None:
    w = FakeWindow()
    w.engine.installed = _installed("refusal_modified")
    d = ModelManagerDialog(w, w)
    d.run_installed()
    assert not d.capability_choose.isEnabled() and d.behaviour_warning.isHidden()
    d.installed_list.setCurrentRow(0)
    text = d.behaviour_label.text()
    assert "Refusals modified" in text and "the publisher" in text and "org/base" in text
    assert not d.behaviour_warning.isHidden()
    for widget in (d.capability_name, d.capability_choose, d.behaviour_value, d.behaviour_set):
        assert widget.property(HUMAN_ONLY) and widget.focusPolicy() & QtCore.Qt.FocusPolicy.TabFocus
    QTest.keyClicks(d.capability_name, "llm")
    QTest.keyClick(d.capability_choose, QtCore.Qt.Key.Key_Space)
    assert w.engine.human == [("models.capability.choose", {"capability": "llm", "model": "org/m", "revision": "v1"})]
    assert not any(c[0] == "models.capability.choose" for c in w.engine.calls)
    assert "llm" in d.installed_info.text()


def test_an_unlabelled_model_has_no_warning_and_only_the_user_sets_the_label(app: Any) -> None:
    w = FakeWindow()
    w.engine.installed = _installed("unknown", None)
    d = ModelManagerDialog(w, w)
    d.run_installed()
    d.installed_list.setCurrentRow(0)
    assert "Not stated" in d.behaviour_label.text() and d.behaviour_warning.isHidden()
    d.behaviour_value.setCurrentIndex(d.behaviour_value.findData("low_restriction"))
    QTest.keyClick(d.behaviour_set, QtCore.Qt.Key.Key_Space)
    assert w.engine.human == [("models.behaviour.set", {"model": "org/m", "revision": "v1", "behaviour": "low_restriction"})]
    assert "does not filter" in d.content_rules.text()


def test_a_conversion_is_installed_only_by_the_users_button(app: Any, monkeypatch: pytest.MonkeyPatch) -> None:
    w = FakeWindow()
    w.engine.stores = [{"index": 0, "root": "/a"}]
    d = ModelManagerDialog(w, w)
    d.import_path.setText("/models/m.pt")
    for key, value in (("id", "test/m"), ("revision", "v1"), ("family", "f"), ("sourceUrl", "u"), ("capability", "c")):
        d.import_fields[key].setText(value)
    assert not d.convert_approve.isEnabled() and d.convert_approve.objectName() == ""
    d._convert_job = 7
    d._conversion = {"store": 0, "source": "/models/m.pt"}
    status = '{"conversion": "convert-1", "tensors": 2, "shared": ["b"], "dropped": []}'
    d._follow_convert([{"id": 7, "finished": True, "status": status}])
    assert d.convert_approve.isEnabled() and "2" in d.import_result.text()
    monkeypatch.setattr(d, "_keep_original", lambda _p: True)
    d.run_convert_approve()
    assert any(c[0] == "models.convert.approve" and c[1]["conversion"] == "convert-1" for c in w.engine.human)
    assert not any(c[0] == "models.convert.approve" for c in w.engine.calls)


def test_an_adapter_is_attached_to_a_base_only_by_the_users_button(app: Any) -> None:
    w = FakeWindow()
    files = [{"sha256": "a" * 64, "fileName": "adapter_config.json", "sizeBytes": 1, "stores": []}]
    lora: dict[str, Any] = {"id": "org/lora", "state": "installed", "files": files}
    base: dict[str, Any] = {"id": "org/base", "state": "installed", "files": [{**files[0], "fileName": "model.safetensors"}]}
    w.engine.installed = {"database": True, "models": [lora, base]}
    d = ModelManagerDialog(w, w)
    d.run_installed()
    d.installed_list.setCurrentRow(1)
    assert d.adapter_attach.isHidden()
    d.installed_list.setCurrentRow(0)
    assert not d.adapter_attach.isHidden() and d.adapter_attach.property(HUMAN_ONLY)
    assert ("models.lineage", {"key": "org/lora"}) in w.engine.calls
    d.run_attach_adapter()
    assert w.engine.human == [("models.adapter.attach", {"key": "org/lora", "base": "org/base"})]
    text = lineage_text({"madeFrom": [{"relation": "adapter_of", "parentKey": "org/base"}], "adapters": ["org/x"]})
    assert "Adapter of: org/base" in text and "org/x" in text
