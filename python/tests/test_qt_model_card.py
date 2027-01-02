"""The data sheet, the tensor list and the store warning (CFA4-MODEL-MANAGER-001 15.3/J, AC-54)."""

from __future__ import annotations

import os
from typing import Any

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

import pytest

pytest.importorskip("PySide6")

from PySide6 import QtWidgets  # noqa: E402

from cfa4_qt.model_card import ModelCardDialog, card_text  # noqa: E402

MODEL: dict[str, Any] = {
    "id": "a/b@v1",
    "revision": "v1",
    "details": {
        "sourceUrl": "https://example.org/m",
        "verdict": "suspicious",
        "tensorCount": 2,
        "parameterCount": 1234567,
        "dtypes": {"F32": 2},
        "findings": [{"file": "config.json", "severity": "high", "description": "names code"}],
        "files": [{"fileName": "model.safetensors", "sizeBytes": 1024, "sha256": "ab" * 32}],
    },
}


@pytest.fixture(scope="module")
def app() -> Any:
    return QtWidgets.QApplication.instance() or QtWidgets.QApplication([])


class Engine:
    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, Any]]] = []

    def execute(
        self, command: str, params: dict[str, Any] | None = None, on_reply: Any = None, on_error: Any = None
    ) -> int:
        self.calls.append((command, params or {}))
        tensor = {"name": "enc.weight", "dtype": "F32", "shape": [2, 2], "file": "model.safetensors"}
        reply = {"models": [MODEL]} if command == "models.installed" else {"matched": 900, "tensors": [tensor]}
        on_reply(reply, None)
        return 0


def test_the_card_shows_what_was_found_and_never_says_safe(app: Any) -> None:
    text = card_text(MODEL)
    for part in ("https://example.org/m", "v1", "F32: 2", "1\u00a0234\u00a0567", "config.json", "names code", "ab" * 32):
        assert part in text
    assert "safe " not in text.lower()
    unchecked = card_text({"id": "x", "details": {}})
    assert "Not checked" in unchecked and "No known problem" not in unchecked


def test_the_tensor_list_is_asked_for_with_the_search_text(app: Any) -> None:
    engine = Engine()
    dialog = ModelCardDialog(engine, "a/b@v1")
    assert engine.calls == [("models.installed", {"key": "a/b@v1"})]
    dialog.search.setText(" enc ")
    dialog.show_tensors.click()
    assert engine.calls[-1] == ("models.tensors", {"key": "a/b@v1", "search": "enc"})
    assert dialog.tensors.count() == 1 and "enc.weight" in dialog.tensors.item(0).text()
    assert "900" in dialog.note.text()
