"""Tools ▸ Model Manager… (MM-UI, plan CFA4-MODEL-MANAGER-001).

A non-modal dialog over the engine's ``models.*`` commands: the model stores the user chose (there is
no default: until one is chosen imports and downloads are refused), the llmfit verdict of a language
model on given hardware, and the explicit move of one model between two stores. The dialog holds no
model logic and downloads nothing.

Every widget has an automation id (``modelManager.*``) and the state is readable and settable as JSON
(``ui_state`` / ``set_ui_state``).
"""

from __future__ import annotations

from typing import Any

from PySide6.QtWidgets import (
    QComboBox,
    QDialog,
    QDoubleSpinBox,
    QFileDialog,
    QFormLayout,
    QGroupBox,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QListWidget,
    QPushButton,
    QSpinBox,
    QVBoxLayout,
    QWidget,
)

from .i18n import fmt, tr

GIB = 1024**3


def verdict_text(verdict: Any) -> str:
    """The engine's llmfit verdict as one line (a value that is not understood is shown as unknown)."""
    if verdict == "NotApplicable":
        return tr("Not applicable (not a language model).")
    if isinstance(verdict, dict) and isinstance(verdict.get("Fit"), dict):
        f = verdict["Fit"]
        return fmt(
            "{fit}, runs on {mode}, about {tps} tokens/s, needs {mem} GB",
            fit=f.get("fit", "?"),
            mode=f.get("mode", "?"),
            tps=round(float(f.get("est_tokens_per_s", 0.0)), 1),
            mem=round(float(f.get("memory_required_gb", 0.0)), 1),
        )
    return tr("Unknown model: no verdict.")


class ModelManagerDialog(QDialog):
    def __init__(self, win: Any, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.win = win
        self.engine = win.engine
        self.setObjectName("dialog.modelManager")
        self.setWindowTitle(tr("Model Manager"))
        self.setModal(False)
        self.resize(560, 560)
        self._suggested: str | None = None
        self._stores: list[dict[str, Any]] = []

        root = QVBoxLayout(self)
        stores = QGroupBox(tr("Model stores"))
        sv = QVBoxLayout(stores)
        self.stores = QListWidget()
        self.stores.setObjectName("modelManager.stores")
        sv.addWidget(self.stores)
        self.suggestion = QLabel("")
        self.suggestion.setObjectName("modelManager.suggestion")
        self.suggestion.setWordWrap(True)
        sv.addWidget(self.suggestion)
        row = QHBoxLayout()
        self.path = QLineEdit()
        self.path.setObjectName("modelManager.path")
        self.browse = QPushButton(tr("Browse…"))
        self.browse.setObjectName("modelManager.browse")
        self.browse.clicked.connect(self._browse)
        self.add = QPushButton(tr("Use this folder"))
        self.add.setObjectName("modelManager.addStore")
        self.add.clicked.connect(self.run_choose)
        row.addWidget(self.path, 1)
        row.addWidget(self.browse)
        row.addWidget(self.add)
        sv.addLayout(row)
        root.addWidget(stores)

        move = QGroupBox(tr("Move a model"))
        mf = QFormLayout(move)
        self.model_hash = QLineEdit()
        self.model_hash.setObjectName("modelManager.hash")
        self.model_hash.setPlaceholderText(tr("SHA-256 of the model file"))
        mf.addRow(tr("Model:"), self.model_hash)
        self.source = QComboBox()
        self.source.setObjectName("modelManager.from")
        self.target = QComboBox()
        self.target.setObjectName("modelManager.to")
        mf.addRow(tr("From store:"), self.source)
        mf.addRow(tr("To store:"), self.target)
        self.move_button = QPushButton(tr("Move"))
        self.move_button.setObjectName("modelManager.move")
        self.move_button.clicked.connect(self.run_move)
        mf.addRow("", self.move_button)
        root.addWidget(move)

        fit = QGroupBox(tr("Language model fit"))
        ff = QFormLayout(fit)
        self.model = QLineEdit()
        self.model.setObjectName("modelManager.model")
        ff.addRow(tr("Model:"), self.model)
        self.ram = QDoubleSpinBox()
        self.ram.setObjectName("modelManager.ram")
        self.ram.setRange(1.0, 65536.0)
        self.ram.setValue(16.0)
        self.ram.setSuffix(" GB")
        ff.addRow(tr("RAM:"), self.ram)
        self.vram = QDoubleSpinBox()
        self.vram.setObjectName("modelManager.vram")
        self.vram.setRange(0.0, 65536.0)
        self.vram.setValue(12.0)
        self.vram.setSuffix(" GB")
        ff.addRow(tr("GPU memory (0 = no GPU):"), self.vram)
        self.cores = QSpinBox()
        self.cores.setObjectName("modelManager.cores")
        self.cores.setRange(1, 4096)
        self.cores.setValue(8)
        ff.addRow(tr("CPU cores:"), self.cores)
        self.check = QPushButton(tr("Check fit"))
        self.check.setObjectName("modelManager.fit")
        self.check.clicked.connect(self.run_fit)
        ff.addRow("", self.check)
        self.verdict = QLabel("")
        self.verdict.setObjectName("modelManager.verdict")
        self.verdict.setWordWrap(True)
        ff.addRow("", self.verdict)
        root.addWidget(fit)

        self.status = QLabel("")
        self.status.setObjectName("modelManager.status")
        self.status.setWordWrap(True)
        root.addWidget(self.status)
        close = QPushButton(tr("Close"))
        close.setObjectName("modelManager.close")
        close.clicked.connect(self.close)
        root.addWidget(close)
        self.refresh()

    def _failed(self, message: str) -> None:
        self.status.setText(message)

    def refresh(self) -> None:
        self.engine.execute("models.stores", {}, on_reply=self._got_stores, on_error=self._failed)

    def _got_stores(self, reply: Any, _blob: bytes | None) -> None:
        reply = reply if isinstance(reply, dict) else {}
        self._stores = [s for s in reply.get("stores", []) if isinstance(s, dict)]
        self._suggested = reply.get("suggested") if isinstance(reply.get("suggested"), str) else None
        self.stores.clear()
        for box in (self.source, self.target):
            box.clear()
        for s in self._stores:
            free = s.get("freeBytes")
            label = str(s.get("root", ""))
            if isinstance(free, int):
                label += "  " + fmt("({free} GB free)", free=round(free / GIB, 1))
            self.stores.addItem(label)
            for box in (self.source, self.target):
                box.addItem(label, s.get("index"))
        if not self._stores:
            self.suggestion.setText(
                tr("No model store chosen yet: imports and downloads are refused until you choose one.")
            )
            if self._suggested:
                self.suggestion.setText(self.suggestion.text() + " " + fmt("Suggested: {path}", path=self._suggested))
        else:
            self.suggestion.setText("")

    def _browse(self) -> None:
        folder = QFileDialog.getExistingDirectory(self, tr("Choose the model store"), self._suggested or "")
        if folder:
            self.path.setText(folder)

    def run_choose(self) -> None:
        path = self.path.text().strip()
        if not path:
            self.status.setText(tr("Enter or browse for a folder first."))
            return

        def done(_r: Any, _b: bytes | None) -> None:
            self.status.setText(tr("Model store added."))
            self.refresh()

        self.engine.execute("models.chooseStore", {"path": path}, on_reply=done, on_error=self._failed)

    def run_move(self) -> None:
        a, b = self.source.currentData(), self.target.currentData()
        if a is None or b is None:
            self.status.setText(tr("Choose two stores first."))
            return

        def done(_r: Any, _b: bytes | None) -> None:
            self.status.setText(tr("Model moved."))
            self.refresh()

        self.engine.execute(
            "models.moveModel",
            {"hash": self.model_hash.text().strip(), "from": a, "to": b},
            on_reply=done,
            on_error=self._failed,
        )

    def params_fit(self) -> dict[str, Any]:
        p: dict[str, Any] = {
            "model": self.model.text().strip(),
            "ramGb": self.ram.value(),
            "cpuCores": self.cores.value(),
        }
        if self.vram.value() > 0:
            p["vramGb"] = self.vram.value()
        return p

    def run_fit(self) -> None:
        if not self.model.text().strip():
            self.status.setText(tr("Enter a model name first."))
            return

        def done(reply: Any, _b: bytes | None) -> None:
            self.verdict.setText(verdict_text(reply.get("verdict") if isinstance(reply, dict) else None))

        self.engine.execute("models.fit", self.params_fit(), on_reply=done, on_error=self._failed)

    def ui_state(self) -> dict[str, Any]:
        return {
            "stores": [str(s.get("root", "")) for s in self._stores],
            "suggested": self._suggested,
            "path": self.path.text(),
            "hash": self.model_hash.text(),
            "from": self.source.currentData(),
            "to": self.target.currentData(),
            "model": self.model.text(),
            "ramGb": self.ram.value(),
            "vramGb": self.vram.value(),
            "cpuCores": self.cores.value(),
            "verdict": self.verdict.text(),
        }

    def set_ui_state(self, patch: dict[str, Any]) -> None:
        for key, widget in (("path", self.path), ("hash", self.model_hash), ("model", self.model)):
            if key in patch:
                widget.setText(str(patch[key]))
        for key, spin in (("ramGb", self.ram), ("vramGb", self.vram)):
            if key in patch:
                spin.setValue(float(patch[key]))
        if "cpuCores" in patch:
            self.cores.setValue(int(patch["cpuCores"]))
        for key, box in (("from", self.source), ("to", self.target)):
            if key in patch:
                i = box.findData(patch[key])
                if i >= 0:
                    box.setCurrentIndex(i)


def open_model_manager(win: Any) -> ModelManagerDialog:
    """Shows the dialog (one per window)."""
    dlg = getattr(win, "model_manager", None)
    if dlg is None:
        dlg = ModelManagerDialog(win, win)
        win.model_manager = dlg
    dlg.refresh()
    dlg.show()
    dlg.raise_()
    dlg.activateWindow()
    return dlg
