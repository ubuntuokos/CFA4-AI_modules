"""Camera AI Intelligence panel (F8): preview, rationale, human-only approval.

Analysis runs on the engine (`cameraAi.analyze`) and never writes approved data. Approve and
Reject use the GUI user-gesture path (`engine.executeHuman`); they have no automation id.
Classical CPU analysis runs only with AI disabled. With AI enabled a missing model or GPU blocks.
Runtime flags come from `cameraAi.status` (model journal, worker manifests, GPU probe), not from
caller defaults. An unknown licence warns and asks for one acceptance; it does not prohibit.
"""

from __future__ import annotations

import json
from typing import Any

from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QDialog,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QPlainTextEdit,
    QPushButton,
    QVBoxLayout,
    QWidget,
)

from ..engine import EngineClient
from ..i18n import fmt, tr

CAPABILITIES = (
    ("camera.motion", "Camera Motion Intelligence"),
    ("camera.lens", "Lens Intelligence"),
    ("camera.virtual_match", "Virtual Camera Matching"),
    ("camera.scene", "Camera-to-Scene Intelligence"),
    ("camera.production", "Production Intelligence"),
)

DEFAULT_OBSERVATION = {
    "cameraId": "cam-a",
    "lens": {"focalMm": 35.0, "sensorWidthMm": 36.0},
    "samples": [
        {"tick": 0, "yawDeg": 0.0, "subjectX": 0.5, "subjectY": 0.4, "subjectH": 0.45},
        {"tick": 254016000000, "yawDeg": 8.0, "subjectX": 0.51, "subjectY": 0.4, "subjectH": 0.45},
    ],
}

class CameraAiDialog(QDialog):
    """Preview a Camera AI suggestion and approve or reject it as a person."""

    def __init__(self, engine: EngineClient, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.engine = engine
        self.setWindowTitle(tr("Camera AI Intelligence"))
        self.setObjectName("dialog.cameraAi")
        self._suggestion_id = "sug-1"
        self._status: dict[str, Any] = {}
        layout = QVBoxLayout(self)
        form = QFormLayout()
        self.capability = QComboBox()
        self.capability.setObjectName("cameraAi.capability")
        for cap_id, label in CAPABILITIES:
            self.capability.addItem(tr(label), cap_id)
        self.capability.currentIndexChanged.connect(self._refresh_status)
        form.addRow(tr("Capability"), self.capability)
        self.ai_enabled = QCheckBox(tr("Enable AI model path"))
        self.ai_enabled.setObjectName("cameraAi.aiEnabled")
        form.addRow(self.ai_enabled)
        layout.addLayout(form)
        self.status = QLabel(tr("AI requires a local model and a GPU. Classical analysis runs only with AI disabled. Models are never downloaded automatically."))
        self.status.setObjectName("cameraAi.status")
        self.status.setWordWrap(True)
        layout.addWidget(self.status)
        self.license_warning = QLabel(tr("The model licence is unknown or unclear. You can accept it once; this is a warning, not a prohibition."))
        self.license_warning.setObjectName("cameraAi.licenseWarning")
        self.license_warning.setWordWrap(True)
        self.license_warning.hide()
        layout.addWidget(self.license_warning)
        self.preview = QPlainTextEdit()
        self.preview.setObjectName("cameraAi.preview")
        self.preview.setReadOnly(True)
        layout.addWidget(QLabel(tr("Preview")))
        layout.addWidget(self.preview)
        self.rationale = QPlainTextEdit()
        self.rationale.setObjectName("cameraAi.rationale")
        self.rationale.setReadOnly(True)
        layout.addWidget(QLabel(tr("Rationale")))
        layout.addWidget(self.rationale)
        buttons = QHBoxLayout()
        analyze = QPushButton(tr("Analyze"))
        analyze.setObjectName("cameraAi.analyze")
        analyze.clicked.connect(self._analyze)
        buttons.addWidget(analyze)
        self.accept_license = QPushButton(tr("Accept model licence"))
        self.accept_license.clicked.connect(self._accept_license)
        self.accept_license.hide()
        buttons.addWidget(self.accept_license)
        approve = QPushButton(tr("Approve"))
        approve.clicked.connect(self._approve)
        buttons.addWidget(approve)
        reject = QPushButton(tr("Reject"))
        reject.clicked.connect(self._reject)
        buttons.addWidget(reject)
        layout.addLayout(buttons)
        self._refresh_status()

    def _capability_id(self) -> str:
        return str(self.capability.currentData())

    def _apply_status(self, result: Any) -> None:
        self._status = result if isinstance(result, dict) else {}
        needs = self._status.get("needsAcceptance") is True
        self.license_warning.setVisible(needs)
        self.accept_license.setVisible(needs)

    def _refresh_status(self, _index: int = 0) -> None:
        def on_reply(result: Any, _binary: bytes | None) -> None:
            self._apply_status(result)

        def on_error(message: str) -> None:
            self.status.setText(message)

        self.engine.execute("cameraAi.status", {"capability": self._capability_id()}, on_reply=on_reply, on_error=on_error)

    def _analyze(self) -> None:
        params: dict[str, Any] = {
            "capability": self._capability_id(),
            "observation": DEFAULT_OBSERVATION,
            "suggestionId": self._suggestion_id,
            "aiEnabled": self.ai_enabled.isChecked(),
        }

        def on_reply(result: Any, _binary: bytes | None) -> None:
            suggestion = result.get("suggestion", {}) if isinstance(result, dict) else {}
            self.preview.setPlainText(json.dumps(suggestion.get("preview", {}), indent=2, sort_keys=True))
            self.rationale.setPlainText(str(suggestion.get("rationale", "")))
            path = str(suggestion.get("path", "cpu"))
            warnings = suggestion.get("warnings", [])
            if isinstance(warnings, list) and warnings:
                self.status.setText(fmt("Suggestion pending approval ({path}). Licence warning remains.", path=path))
            else:
                self.status.setText(fmt("Suggestion pending approval ({path}).", path=path))
            self._refresh_status()

        def on_error(message: str) -> None:
            self.status.setText(message)
            if "NeedsAcceptance" in message or "CAMAI_NEEDS_ACCEPTANCE" in message:
                self.license_warning.show()
                self.accept_license.show()
            self._refresh_status()

        self.engine.execute("cameraAi.analyze", params, on_reply=on_reply, on_error=on_error)

    def _accept_license(self) -> None:
        def on_reply(_result: Any, _binary: bytes | None) -> None:
            self.status.setText(tr("Model licence accepted. Analysis continues with a warning."))
            self._refresh_status()

        def on_error(message: str) -> None:
            self.status.setText(message)

        self.engine.execute_human(
            "cameraAi.acceptLicense",
            {"capability": self._capability_id()},
            on_reply=on_reply,
            on_error=on_error,
        )

    def _approve(self) -> None:
        self._decide("cameraAi.approve")

    def _reject(self) -> None:
        self._decide("cameraAi.reject")

    def _decide(self, command: str) -> None:
        def on_reply(result: Any, _binary: bytes | None) -> None:
            suggestion = result.get("suggestion", {}) if isinstance(result, dict) else {}
            self.status.setText(fmt("Decision recorded: {status}", status=str(suggestion.get("status", ""))))

        def on_error(message: str) -> None:
            self.status.setText(message)

        self.engine.execute_human(command, {"suggestionId": self._suggestion_id}, on_reply=on_reply, on_error=on_error)


def open_camera_ai(parent: QWidget, engine: EngineClient) -> CameraAiDialog:
    dialog = CameraAiDialog(engine, parent)
    dialog.show()
    return dialog
