# SPDX-License-Identifier: GPL-3.0-or-later
"""The "Generate…" dialog: what to make and with which installed model. CFA4 downloads no model
and no library; both are chosen by the user and remembered."""

from __future__ import annotations

from PySide6.QtCore import QSettings
from PySide6.QtWidgets import (
    QDialog,
    QDialogButtonBox,
    QFileDialog,
    QFormLayout,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QPlainTextEdit,
    QPushButton,
    QSpinBox,
    QWidget,
)

from ...i18n import tr

MODEL_KEY = "music/model"
LIBRARY_KEY = "music/library"


class GenerateDialog(QDialog):
    def __init__(self, parent: QWidget, settings: QSettings) -> None:
        super().__init__(parent)
        self.setWindowTitle(tr("Generate music"))
        self.settings = settings
        self.prompt = QPlainTextEdit()
        self.prompt.setObjectName("music.generate.prompt")
        self.seconds = QSpinBox()
        self.seconds.setObjectName("music.generate.seconds")
        self.seconds.setRange(1, 600)
        self.seconds.setValue(30)
        self.model = QLineEdit(str(settings.value(MODEL_KEY, "")))
        self.model.setObjectName("music.generate.model")
        self.library = QLineEdit(str(settings.value(LIBRARY_KEY, "")))
        self.library.setObjectName("music.generate.library")
        note = QLabel(
            tr(
                "CFA4 downloads no model. Install the ACE-Step model and libaudiocpp yourself and "
                "accept their licences. Lyrics, tempo and key come from the current version."
            )
        )
        note.setWordWrap(True)
        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        form = QFormLayout(self)
        form.addRow(tr("Describe the music:"), self.prompt)
        form.addRow(tr("Length (seconds):"), self.seconds)
        form.addRow(tr("Model folder:"), self._path("music.generate.model.browse", self.model, True))
        form.addRow(tr("libaudiocpp file:"), self._path("music.generate.library.browse", self.library, False))
        form.addRow(note)
        form.addRow(buttons)

    def _path(self, name: str, field: QLineEdit, folder: bool) -> QHBoxLayout:
        def browse() -> None:
            if folder:
                chosen = QFileDialog.getExistingDirectory(self, tr("Model folder:"), field.text())
            else:
                chosen, _ = QFileDialog.getOpenFileName(self, tr("libaudiocpp file:"), field.text())
            if chosen:
                field.setText(chosen)

        button = QPushButton(tr("Browse…"))
        button.setObjectName(name)
        button.clicked.connect(lambda _checked=False: browse())
        row = QHBoxLayout()
        row.addWidget(field)
        row.addWidget(button)
        return row

    def accept(self) -> None:
        self.settings.setValue(MODEL_KEY, self.model.text().strip())
        self.settings.setValue(LIBRARY_KEY, self.library.text().strip())
        super().accept()
