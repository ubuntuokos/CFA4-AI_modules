"""Tools ▸ Model Manager… (MM-UI, plan CFA4-MODEL-MANAGER-001).

A non-modal dialog over the engine's ``models.*`` commands: the model stores the user chose (there is
no default: until one is chosen imports and downloads are refused), what this computer offers
(``models.resources``), the llmfit verdict of a language model on given hardware, and the explicit move of one model between two stores. The dialog holds no
model logic and downloads nothing.

Every widget has an automation id (``modelManager.*``) and the state is readable and settable as JSON
(``ui_state`` / ``set_ui_state``).
"""

from __future__ import annotations

import json
import os
from datetime import UTC, datetime
from collections.abc import Callable
from typing import Any

from PySide6.QtCore import Qt, QTimer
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
    QMessageBox,
    QPlainTextEdit,
    QPushButton,
    QScrollArea,
    QSpinBox,
    QTabWidget,
    QVBoxLayout,
    QWidget,
)

from .human_only import HUMAN_ONLY
from .model_gate_dialog import ModelGateDialog
from .i18n import N_, decimal, fmt, tr
from .model_card import ModelCardDialog

GIB = 1024**3
# the label the engine gives a ``models.download`` job
DOWNLOAD_PREFIX = "Download model "
MAX_DEVICES = 64  # what an engine sends is untrusted
# the engine keeps at most this many refused downloads
MAX_PENDING = 100
# a store on a file system like exFAT (plan 15.3/E.6)
NO_HARDLINKS = N_("No hard links here: a model of several files cannot be installed in this store.")
# file names a folder preview lists
PREVIEW_LINES = 20


def verdict_text(verdict: Any) -> str:
    """The engine's llmfit verdict as one line (a value that is not understood is shown as unknown)."""
    if verdict == "NotApplicable":
        return tr("Not applicable (not a language model).")
    if isinstance(verdict, dict) and isinstance(verdict.get("Fit"), dict):
        f = verdict["Fit"]
        # no speed for a file llmfit does not list, until it is measured
        speed = f.get("est_tokens_per_s", 0.0)
        return fmt(
            "{fit}, runs on {mode}, about {tps} tokens/s, needs {mem} GB",
            fit=f.get("fit", "?"),
            mode=f.get("mode", "?"),
            tps="?" if speed is None else round(float(speed), 1),
            mem=round(float(f.get("memory_required_gb", 0.0)), 1),
        )
    return tr("Unknown model: no verdict.")


def _positive(value: Any) -> float | None:
    """A finite number above zero, or None (a value that could not be measured stays unknown)."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        f = float(value)
    except OverflowError:
        return None
    return f if 0 < f < float("inf") else None


def _gb(value: float) -> str:
    return decimal(f"{value / GIB:.1f}")


def _memory_text(total: Any, available: Any) -> str:
    """Total and free memory in GB; what was not measured is said to be unknown."""
    t = _positive(total)
    if t is None:
        return tr("unknown")
    free = available if available == 0 and not isinstance(available, bool) else _positive(available)
    if free is None or free > t:
        return fmt("{total} GB, free amount unknown", total=_gb(t))
    return fmt("{total} GB, {free} GB free", total=_gb(t), free=_gb(free))


def device_text(device: dict[str, Any]) -> str:
    """One device of ``models.resources`` as a line."""
    kind = str(device.get("kind") or "")
    name = str(device.get("model") or device.get("id") or "")
    parts = [f"{kind.upper()}  {name}".strip()]
    if kind == "Cpu":
        threads = _positive(device.get("logicalThreads")) or _positive(device.get("physicalCores"))
        if threads is not None:
            parts.append(fmt("{n} threads", n=int(threads)))
        parts.append(fmt("RAM: {memory}", memory=_memory_text(device.get("totalRamBytes"), device.get("availableRamBytes"))))
    elif kind == "Gpu":
        vram = _memory_text(device.get("dedicatedVramTotalBytes"), device.get("dedicatedVramAvailableBytes"))
        parts.append(fmt("GPU memory: {memory}", memory=vram))
        shared = _positive(device.get("sharedMemoryTotalBytes"))
        if shared is not None:
            parts.append(fmt("shared system memory: {total} GB", total=_gb(shared)))
    if device.get("available") is False:
        parts.append(tr("not available"))
    return "  \u00b7  ".join(parts)


def _record(entry: dict[str, Any]) -> dict[str, Any]:
    record = entry.get("record")
    return record if isinstance(record, dict) else {}


def pending_title(entry: dict[str, Any]) -> str:
    """``id@revision`` of a download that waits for a licence decision."""
    record = _record(entry)
    return f"{record.get('id', '?')}@{record.get('revision', '?')}"


def pending_details(entry: dict[str, Any]) -> str:
    """Everything the user decides on, as plain text: the values are the caller's, not verified."""
    record = _record(entry)
    lic = record.get("license")
    lic = lic if isinstance(lic, dict) else {}
    source = record.get("source")
    source = source if isinstance(source, dict) else {}
    lines = [f"{tr('Model')}: {pending_title(entry)}"]
    for label, key in (
        (tr("Weights"), "weights"),
        (tr("Dataset"), "dataset"),
        (tr("Code"), "code"),
        (tr("Dependencies"), "dependencies"),
    ):
        lines.append(f"{label}: {lic.get(key, '?')}")
    lines.append(f"{tr('Source')}: {source.get('url', '?')}")
    files = record.get("artifacts")
    for f in files if isinstance(files, list) else []:
        if isinstance(f, dict):
            lines.append(f"{f.get('file_name', '?')}  SHA-256 {f.get('sha256', '?')}")
    warnings = entry.get("warnings")
    if isinstance(warnings, list) and warnings:
        lines.append(f"{tr('Warnings')}: {', '.join(str(w) for w in warnings)}")
    return "\n".join(lines)


def preview_text(reply: Any) -> str:
    """The preview of a model folder as a few lines."""
    r = reply if isinstance(reply, dict) else {}
    files = [f for f in r.get("files", []) if isinstance(f, dict)]
    size = decimal(f"{int(r.get('total_bytes') or 0) / GIB:.2f}")
    lines = [fmt("Files to import: {count} ({size} GB)", count=str(len(files)), size=size)]
    lines += [f"  {f.get('path', '')}" for f in files[:PREVIEW_LINES]]
    skipped = [s for s in r.get("skipped", []) if isinstance(s, dict)]
    if skipped:
        names = ", ".join(str(s.get("path", "")) for s in skipped[:PREVIEW_LINES])
        lines.append(fmt("Left out: {names}", names=names))
    if r.get("needs_conversion"):
        lines.append(tr("The weights are pickle files: they must be converted first."))
    return "\n".join(lines)


def import_outcome(job: dict[str, Any]) -> str:
    """The finished ``models.import`` job as one line."""
    result = job.get("result")
    error = result.get("error") if isinstance(result, dict) else None
    if error == "cancelled":
        return tr("Cancelled")
    if error:
        return fmt("Import failed: {why}", why=str(error))
    try:
        first = json.loads(str(job.get("status") or ""))["results"][0]
        status, why = str(first["status"]), str(first.get("detail") or "")
    except (ValueError, KeyError, IndexError, TypeError, AttributeError):
        return fmt("Import failed: {why}", why="?")
    if status == "installed":
        return tr("Installed")
    if status == "alreadyPresent":
        return tr("Already in the store.")
    if status == "quarantined":
        return fmt("Quarantined: {why}", why=why)
    return fmt("Refused: {why}", why=why)


BEHAVIOURS = ("unknown", "standard", "low_restriction", "refusal_modified")
RESTRICTED = ("low_restriction", "refusal_modified")


def behaviour_text(behaviour: Any) -> str:
    words = {
        "unknown": tr("Not stated"),
        "standard": tr("Standard"),
        "low_restriction": tr("Less restrictive"),
        "refusal_modified": tr("Refusals modified"),
    }
    return words.get(str(behaviour), str(behaviour))


def label_text(model: dict[str, Any]) -> str:
    """The claimed refusal behaviour of one ``models.installed`` row, with who claimed it."""
    lines = [fmt("Behaviour: {behaviour}", behaviour=behaviour_text(model.get("behaviour") or "unknown"))]
    source = model.get("behaviourSource")
    if source:
        who = tr("the publisher") if source == "publisher" else tr("you")
        lines.append(fmt("Stated by: {source}", source=who))
    if model.get("baseModel"):
        lines.append(fmt("Base model: {model}", model=model["baseModel"]))
    return "\n".join(lines)


def lineage_text(reply: Any) -> str:
    """What ``models.lineage`` says: what the model was made from, and its adapters."""
    r = reply if isinstance(reply, dict) else {}
    words = {
        "adapter_of": N_("Adapter of: {model}"),
        "converted_from": N_("Converted from: {model}"),
        "merged_from": N_("Merged from: {model}"),
        "quantized_from": N_("Quantized from: {model}"),
    }
    lines = [
        fmt(words[str(link.get("relation"))], model=str(link.get("parentKey")))
        for link in r.get("madeFrom") or []
        if isinstance(link, dict) and str(link.get("relation")) in words
    ]
    adapters = [str(a) for a in r.get("adapters") or []]
    if adapters:
        lines.append(fmt("Adapters: {names}", names=", ".join(adapters[:20])))
    return "\n".join(lines)


def conversion_outcome(job: dict[str, Any]) -> tuple[str, str | None]:
    """The finished ``models.convert`` job: what to show, and the conversion to decide about."""
    result = job.get("result")
    error = result.get("error") if isinstance(result, dict) else None
    if error == "cancelled":
        return tr("Cancelled"), None
    if error:
        return fmt("Conversion failed: {why}", why=str(error)), None
    try:
        done = json.loads(str(job.get("status") or ""))
        conversion, count = str(done["conversion"]), int(done["tensors"])
        shared = [str(n) for n in done.get("shared") or []]
        dropped = [str(n) for n in done.get("dropped") or []]
    except (ValueError, KeyError, TypeError, AttributeError):
        return fmt("Conversion failed: {why}", why="?"), None
    lines = [fmt("Converted {count} tensors. Check the fields, then install the result.", count=count)]
    if shared:
        lines.append(fmt("Written separately (shared before): {names}", names=", ".join(shared[:20])))
    if dropped:
        lines.append(fmt("Left out: {names}", names=", ".join(dropped[:20])))
    return "\n".join(lines), conversion


def state_text(state: Any) -> str:
    """A recorded model state as a word; an unknown one is shown as it is."""
    words = {
        "installed": tr("Installed"),
        "quarantined": tr("Quarantined"),
        "update_available": tr("Update available"),
        "incompatible": tr("Incompatible"),
        "retired": tr("Retired"),
        "blocked": tr("Blocked"),
    }
    return words.get(str(state), str(state))


class ModelManagerDialog(QDialog):
    def __init__(self, win: Any, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.win = win
        self.engine = win.engine
        self.setObjectName("dialog.modelManager")
        self.setWindowTitle(tr("Model Manager"))
        self.setModal(False)
        self.resize(600, 560)
        self._suggested: str | None = None
        self._stores: list[dict[str, Any]] = []

        root = QVBoxLayout(self)
        self.tabs = QTabWidget()
        self.tabs.setObjectName("modelManager.tabs")
        root.addWidget(self.tabs, 1)
        catalog_tab = QWidget()
        storage_tab = QWidget()
        fit_tab = QWidget()
        storage = QVBoxLayout(storage_tab)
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
        storage.addWidget(stores)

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
        storage.addWidget(move)
        storage.addStretch(1)

        fit_layout = QVBoxLayout(fit_tab)
        self._build_resources(fit_layout)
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
        # the fields the user set by hand: measured values no longer overwrite them
        self._typed: set[str] = set()
        for key, spin in (("ramGb", self.ram), ("vramGb", self.vram), ("cpuCores", self.cores)):
            spin.valueChanged.connect(lambda _v, k=key: self._typed.add(k))
        self.check = QPushButton(tr("Check fit"))
        self.check.setObjectName("modelManager.fit")
        self.check.clicked.connect(self.run_fit)
        ff.addRow("", self.check)
        self.verdict = QLabel("")
        self.verdict.setObjectName("modelManager.verdict")
        self.verdict.setWordWrap(True)
        ff.addRow("", self.verdict)
        fit_layout.addWidget(fit)
        fit_layout.addStretch(1)
        self._build_catalog(catalog_tab)
        # catalogue, installed and compatible stay three separate things (plan CFA4-NVIDIA-BUILD-MODEL-MANAGER-001 E2)
        downloads_tab = QWidget()
        self._build_downloads(downloads_tab)
        self.tabs.addTab(catalog_tab, tr("Catalog"))
        self.tabs.addTab(downloads_tab, tr("Download"))
        installed_tab = QWidget()
        self._build_installed(installed_tab)
        self.tabs.addTab(installed_tab, tr("Installed"))
        history_tab = QWidget()
        self._build_history(history_tab)
        self.tabs.addTab(history_tab, tr("History"))
        self.tabs.addTab(fit_tab, tr("Compatibility"))
        self.tabs.addTab(storage_tab, tr("Storage"))
        settings_tab = QWidget()
        self._build_settings(settings_tab)
        self.tabs.addTab(settings_tab, tr("Settings"))

        self.status = QLabel("")
        self.status.setObjectName("modelManager.status")
        self.status.setWordWrap(True)
        root.addWidget(self.status)
        close = QPushButton(tr("Close"))
        close.setObjectName("modelManager.close")
        close.clicked.connect(self.close)
        root.addWidget(close)
        self.refresh()
        self.run_downloads_refresh()
        self.run_settings()

    def _build_resources(self, layout: QVBoxLayout) -> None:
        """What was measured on this computer (``models.resources``, plan 6h E5b). Read only."""
        box = QGroupBox(tr("This computer"))
        v = QVBoxLayout(box)
        self.resources_list = QListWidget()
        self.resources_list.setObjectName("modelManager.resources.list")
        self.resources_list.setMaximumHeight(110)
        v.addWidget(self.resources_list)
        self.resources_note = QLabel("")
        self.resources_note.setObjectName("modelManager.resources.note")
        self.resources_note.setWordWrap(True)
        v.addWidget(self.resources_note)
        self.resources_refresh = QPushButton(tr("Refresh"))
        self.resources_refresh.setObjectName("modelManager.resources.refresh")
        self.resources_refresh.clicked.connect(self.run_resources)
        v.addWidget(self.resources_refresh)
        layout.addWidget(box)

    def run_resources(self) -> None:
        self.engine.execute("models.resources", {}, on_reply=self._got_resources, on_error=self._no_resources)

    def _no_resources(self, message: str) -> None:
        self.resources_list.clear()
        self.resources_note.setText(message)

    def _got_resources(self, reply: Any, _blob: bytes | None) -> None:
        r = reply if isinstance(reply, dict) else {}
        measured = r.get("measured")
        devices = measured.get("devices") if isinstance(measured, dict) else None
        self.resources_list.clear()
        for d in (devices if isinstance(devices, list) else [])[:MAX_DEVICES]:
            if isinstance(d, dict):
                self.resources_list.addItem(device_text(d))
        if self.resources_list.count() == 0:
            self.resources_note.setText(tr("No device could be detected."))
        elif r.get("partial"):
            self.resources_note.setText(tr("Some hardware could not be read: the list may be incomplete."))
        else:
            self.resources_note.setText("")
        derived = r.get("derived")
        fit = derived.get("fit") if isinstance(derived, dict) else None
        if isinstance(fit, dict):
            self._fill_measured(fit)
        kinds = [d.get("kind") for d in (devices if isinstance(devices, list) else []) if isinstance(d, dict)]
        if "Cpu" in kinds and "Gpu" not in kinds and not r.get("partial") and "vramGb" not in self._typed:
            # the whole list was read and it holds no GPU: the form says that as 0
            self.vram.blockSignals(True)
            self.vram.setValue(0.0)
            self.vram.blockSignals(False)

    def _fill_measured(self, fit: dict[str, Any]) -> None:
        """Measured values are the defaults of the fit form; a value the user set stays."""
        for key, spin in (("ramGb", self.ram), ("vramGb", self.vram), ("cpuCores", self.cores)):
            value = _positive(fit.get(key))
            if value is None or key in self._typed:
                continue
            spin.blockSignals(True)
            if isinstance(spin, QSpinBox):
                spin.setValue(int(min(value, spin.maximum())))
            else:
                spin.setValue(min(value, spin.maximum()))
            spin.blockSignals(False)

    def _build_catalog(self, tab: QWidget) -> None:
        v = QVBoxLayout(tab)
        row = QHBoxLayout()
        self.catalog_path = QLineEdit()
        self.catalog_path.setObjectName("modelManager.catalog.path")
        self.catalog_browse = QPushButton(tr("Browse…"))
        self.catalog_browse.setObjectName("modelManager.catalog.browse")
        self.catalog_browse.clicked.connect(self._browse_catalog)
        self.catalog_import = QPushButton(tr("Import snapshot"))
        self.catalog_import.setObjectName("modelManager.catalog.import")
        self.catalog_import.clicked.connect(self.run_catalog_import)
        row.addWidget(self.catalog_path, 1)
        row.addWidget(self.catalog_browse)
        row.addWidget(self.catalog_import)
        v.addLayout(row)
        frow = QHBoxLayout()
        self.catalog_text = QLineEdit()
        self.catalog_text.setObjectName("modelManager.catalog.search")
        self.catalog_text.returnPressed.connect(self.run_catalog_list)
        self.catalog_find = QPushButton(tr("Search"))
        self.catalog_find.setObjectName("modelManager.catalog.find")
        self.catalog_find.clicked.connect(self.run_catalog_list)
        frow.addWidget(self.catalog_text, 1)
        frow.addWidget(self.catalog_find)
        v.addLayout(frow)
        self.catalog_list = QListWidget()
        self.catalog_list.setObjectName("modelManager.catalog.entries")
        v.addWidget(self.catalog_list, 1)
        self.catalog_info = QLabel("")
        self.catalog_info.setObjectName("modelManager.catalog.info")
        self.catalog_info.setWordWrap(True)
        v.addWidget(self.catalog_info)
        self._catalog_rows: list[dict[str, Any]] = []

    def _build_installed(self, tab: QWidget) -> None:
        """The models the database records (``models.installed``). Choosing one fills the move form."""
        v = QVBoxLayout(tab)
        self.installed_list = QListWidget()
        self.installed_list.setObjectName("modelManager.installed.list")
        self.installed_list.currentRowChanged.connect(self._pick_installed)
        v.addWidget(self.installed_list, 1)
        self.installed_info = QLabel("")
        self.installed_info.setObjectName("modelManager.installed.info")
        self.installed_info.setWordWrap(True)
        v.addWidget(self.installed_info)
        self.installed_refresh = QPushButton(tr("Refresh"))
        self.installed_refresh.setObjectName("modelManager.installed.refresh")
        self.installed_refresh.clicked.connect(self.run_installed)
        v.addWidget(self.installed_refresh)
        self.installed_card = QPushButton(tr("Data sheet…"))
        self.installed_card.setObjectName("modelManager.installed.card")
        self.installed_card.setAutoDefault(False)
        self.installed_card.clicked.connect(self.run_card)
        v.addWidget(self.installed_card)
        self.installed_delete = QPushButton(tr("Delete model…"))
        # deleting is a human decision (R5.12): no automation id
        self.installed_delete.setProperty(HUMAN_ONLY, True)
        self.installed_delete.clicked.connect(self.run_delete)
        v.addWidget(self.installed_delete)
        self._installed: list[dict[str, Any]] = []
        self._build_lineage(v)
        self._build_builtin(v)
        self._build_behaviour(v)
        self._build_import(v)

    def _build_lineage(self, v: QVBoxLayout) -> None:
        """What the chosen model was made from, and for an adapter the choice of its base model
        (``models.adapter.attach``, the user's own decision)."""
        self.lineage_label = QLabel("")
        self.lineage_label.setObjectName("modelManager.installed.lineage")
        self.lineage_label.setTextFormat(Qt.TextFormat.PlainText)
        self.lineage_label.setWordWrap(True)
        v.addWidget(self.lineage_label)
        row = QHBoxLayout()
        self.adapter_base = QComboBox()
        self.adapter_base.setObjectName("modelManager.installed.adapterBase")
        self.adapter_attach = QPushButton(tr("Attach to base model"))
        self.adapter_attach.setObjectName("modelManager.installed.attach")
        self.adapter_attach.setAutoDefault(False)
        self.adapter_attach.clicked.connect(self.run_attach_adapter)
        row.addWidget(self.adapter_base, 1)
        row.addWidget(self.adapter_attach)
        v.addLayout(row)
        for w in (self.adapter_base, self.adapter_attach):
            w.setProperty(HUMAN_ONLY, True)
        self._show_lineage(None)

    def _show_lineage(self, model: dict[str, Any] | None) -> None:
        self.lineage_label.setText("")
        adapter = model is not None and any(
            isinstance(f, dict) and f.get("fileName") == "adapter_config.json" for f in model.get("files") or []
        )
        self.adapter_base.clear()
        if adapter and model is not None:
            for other in dict.fromkeys(str(r["model"].get("id", "")) for r in self._installed):
                if other != model.get("id"):
                    self.adapter_base.addItem(other, other)
        for w in (self.adapter_base, self.adapter_attach):
            w.setVisible(adapter)
        if model is None:
            return
        key = model.get("id")

        def done(reply: Any, _blob: bytes | None) -> None:
            picked = self._picked_model()
            if picked is not None and picked.get("id") == key:
                self.lineage_label.setText(lineage_text(reply))

        self.engine.execute("models.lineage", {"key": key}, on_reply=done, on_error=self._failed)

    def run_attach_adapter(self) -> None:
        m, base = self._picked_model(), self.adapter_base.currentData()
        if m is None or not base:
            return

        def done(_reply: Any, _blob: bytes | None) -> None:
            self.installed_info.setText(
                tr("The sizes match the base model. This does not prove that the adapter was trained on it.")
            )
            self._show_lineage(m)

        params = {"key": m.get("id"), "base": base}
        self.engine.execute_human("models.adapter.attach", params, on_reply=done, on_error=self._failed)

    def _build_builtin(self, v: QVBoxLayout) -> None:
        """The models the engine runs itself (``models.builtin.list``, plan 16.2/5).

        Withdrawing a permission is a human decision (R5.12): the button has no automation id.
        """
        box = QGroupBox(tr("Built-in models"))
        bv = QVBoxLayout(box)
        self.builtin_list = QListWidget()
        self.builtin_list.setObjectName("modelManager.builtin.list")
        self.builtin_list.currentRowChanged.connect(lambda _row: self._builtin_buttons())
        bv.addWidget(self.builtin_list)
        self.builtin_manage = QPushButton(tr("Manage…"))
        self.builtin_manage.setObjectName("modelManager.builtin.manage")
        self.builtin_manage.clicked.connect(self.manage_builtin)
        bv.addWidget(self.builtin_manage)
        self.builtin_revoke = QPushButton(tr("Withdraw permission"))
        self.builtin_revoke.setProperty(HUMAN_ONLY, True)
        self.builtin_revoke.clicked.connect(self.revoke_builtin)
        bv.addWidget(self.builtin_revoke)
        self.builtin_delete = QPushButton(tr("Delete model…"))
        self.builtin_delete.setProperty(HUMAN_ONLY, True)
        self.builtin_delete.clicked.connect(self.delete_builtin)
        bv.addWidget(self.builtin_delete)
        v.addWidget(box)
        self._builtin: list[dict[str, Any]] = []
        self._builtin_buttons()

    def run_builtin(self) -> None:
        self.engine.execute("models.builtin.list", {}, on_reply=self._got_builtin, on_error=self._failed)

    def _got_builtin(self, reply: Any, _blob: bytes | None) -> None:
        entries = reply.get("entries") if isinstance(reply, dict) else None
        self._builtin = [e for e in entries if isinstance(e, dict)] if isinstance(entries, list) else []
        row = self.builtin_list.currentRow()
        self.builtin_list.clear()
        for e in self._builtin:
            state = [
                tr("Installed") if e.get("installed") is True else tr("Not downloaded"),
                tr("Allowed to run") if e.get("approved") is True else tr("Not allowed to run"),
            ]
            self.builtin_list.addItem(f"{e.get('name', '')} — {', '.join(state)}")
        if 0 <= row < len(self._builtin):
            self.builtin_list.setCurrentRow(row)
        self._builtin_buttons()

    def _builtin_entry(self) -> dict[str, Any] | None:
        row = self.builtin_list.currentRow()
        return self._builtin[row] if 0 <= row < len(self._builtin) else None

    def _builtin_buttons(self) -> None:
        entry = self._builtin_entry()
        self.builtin_manage.setEnabled(entry is not None)
        self.builtin_revoke.setEnabled(entry is not None and entry.get("approved") is True)
        self.builtin_delete.setEnabled(entry is not None and entry.get("installed") is True)

    def manage_builtin(self) -> None:
        entry = self._builtin_entry()
        if entry is None:
            return
        self.gate = ModelGateDialog(self.engine, str(entry.get("module")), str(entry.get("id")), parent=self)
        self.gate.finished.connect(lambda _r: self.run_builtin())
        self.gate.open()

    def revoke_builtin(self) -> None:
        entry = self._builtin_entry()
        if entry is None:
            return
        params = {"record": entry.get("record"), "module": entry.get("module")}
        self.engine.execute_human("models.run.revoke", params, on_reply=lambda _r, _b: self.run_builtin(), on_error=self._failed)

    def _build_behaviour(self, v: QVBoxLayout) -> None:
        """The label of the chosen model, and the two decisions only the user takes: the model of a
        capability (``models.capability.choose``) and the label (``models.behaviour.set``)."""
        self.behaviour_label = QLabel("")
        self.behaviour_label.setObjectName("modelManager.installed.behaviour")
        self.behaviour_label.setTextFormat(Qt.TextFormat.PlainText)
        self.behaviour_label.setWordWrap(True)
        v.addWidget(self.behaviour_label)
        self.behaviour_warning = QLabel(
            tr("This model is described as less restrictive, or its refusal behaviour was changed. It can follow instructions hidden in media or documents more easily.")
        )
        self.behaviour_warning.setObjectName("modelManager.installed.warning")
        self.behaviour_warning.setWordWrap(True)
        self.behaviour_warning.setVisible(False)
        v.addWidget(self.behaviour_warning)
        row = QHBoxLayout()
        self.capability_name = QLineEdit()
        self.capability_name.setObjectName("modelManager.installed.capability")
        self.capability_name.setPlaceholderText(tr("Capability:"))
        self.capability_choose = QPushButton(tr("Use for this capability"))
        self.capability_choose.setObjectName("modelManager.installed.choose")
        self.capability_choose.setAutoDefault(False)
        self.capability_choose.clicked.connect(self.run_choose_model)
        row.addWidget(self.capability_name, 1)
        row.addWidget(self.capability_choose)
        v.addLayout(row)
        row = QHBoxLayout()
        self.behaviour_value = QComboBox()
        self.behaviour_value.setObjectName("modelManager.installed.behaviourValue")
        for value in BEHAVIOURS:
            self.behaviour_value.addItem(behaviour_text(value), value)
        self.behaviour_set = QPushButton(tr("Set the behaviour"))
        self.behaviour_set.setObjectName("modelManager.installed.setBehaviour")
        self.behaviour_set.setAutoDefault(False)
        self.behaviour_set.clicked.connect(self.run_set_behaviour)
        row.addWidget(self.behaviour_value, 1)
        row.addWidget(self.behaviour_set)
        v.addLayout(row)
        for w in (self.capability_name, self.capability_choose, self.behaviour_value, self.behaviour_set):
            w.setProperty(HUMAN_ONLY, True)
        self._show_behaviour(None)

    def _show_behaviour(self, model: dict[str, Any] | None) -> None:
        self.behaviour_label.setText(label_text(model) if model else "")
        behaviour = str(model.get("behaviour") or "unknown") if model else "unknown"
        self.behaviour_warning.setVisible(behaviour in RESTRICTED)
        self.behaviour_value.setCurrentIndex(max(0, self.behaviour_value.findData(behaviour)))
        for w in (self.capability_name, self.capability_choose, self.behaviour_value, self.behaviour_set):
            w.setEnabled(model is not None)

    def _picked_model(self) -> dict[str, Any] | None:
        row = self.installed_list.currentRow()
        return self._installed[row]["model"] if 0 <= row < len(self._installed) else None

    def run_choose_model(self) -> None:
        m, capability = self._picked_model(), self.capability_name.text().strip()
        if m is None or not capability:
            return
        params = {"capability": capability, "model": m.get("id"), "revision": m.get("revision")}

        def done(_reply: Any, _blob: bytes | None) -> None:
            self.installed_info.setText(fmt("The model was chosen for {capability}.", capability=capability))

        self.engine.execute_human("models.capability.choose", params, on_reply=done, on_error=self._failed)

    def run_set_behaviour(self) -> None:
        m = self._picked_model()
        if m is None:
            return
        params = {"model": m.get("id"), "revision": m.get("revision"), "behaviour": self.behaviour_value.currentData()}

        def done(_reply: Any, _blob: bytes | None) -> None:
            self.run_installed()

        self.engine.execute_human("models.behaviour.set", params, on_reply=done, on_error=self._failed)

    def _build_import(self, v: QVBoxLayout) -> None:
        """A model file the user already has (``models.import``, plan 1.12 F3-b). The engine measures
        and checks the file; the form only sends what the user states."""
        self.import_toggle = QPushButton(tr("Import a model file"))
        self.import_toggle.setObjectName("modelManager.import.open")
        self.import_toggle.setCheckable(True)
        v.addWidget(self.import_toggle)
        form = QWidget()
        f = QFormLayout(form)
        row = QHBoxLayout()
        self.import_path = QLineEdit()
        self.import_path.setObjectName("modelManager.import.path")
        browse = QPushButton(tr("Browse…"))
        browse.setObjectName("modelManager.import.browse")
        browse.clicked.connect(self._browse_import)
        row.addWidget(self.import_path, 1)
        row.addWidget(browse)
        folder = QPushButton(tr("Model folder…"))
        folder.setObjectName("modelManager.import.folder")
        folder.clicked.connect(self._browse_folder)
        row.addWidget(folder)
        f.addRow(tr("File or folder:"), row)
        self.import_preview = QLabel("")
        self.import_preview.setObjectName("modelManager.import.preview")
        self.import_preview.setTextFormat(Qt.TextFormat.PlainText)
        self.import_preview.setWordWrap(True)
        f.addRow(self.import_preview)
        self.import_path.editingFinished.connect(self.run_import_preview)
        self.import_store = QComboBox()
        self.import_store.setObjectName("modelManager.import.store")
        f.addRow(tr("Store:"), self.import_store)
        # engine parameter -> field
        self.import_fields: dict[str, QLineEdit] = {}
        for key, label in (
            ("id", tr("Model id:")),
            ("revision", tr("Revision:")),
            ("family", tr("Family:")),
            ("sourceUrl", tr("Source URL:")),
            ("capability", tr("Capability:")),
            ("licenseWeights", tr("Weights")),
            ("licenseDataset", tr("Dataset")),
            ("licenseCode", tr("Code")),
            ("licenseDependencies", tr("Dependencies")),
            ("expectedSha256", tr("Expected SHA-256 (optional):")),
        ):
            edit = QLineEdit()
            edit.setObjectName(f"modelManager.import.{key}")
            self.import_fields[key] = edit
            f.addRow(label, edit)
        note = QLabel(
            tr(
                "The source URL is what you state: the model is recorded as unverified. "
                "An empty licence field means unknown."
            )
        )
        note.setWordWrap(True)
        f.addRow(note)
        self.import_button = QPushButton(tr("Import file"))
        self.import_button.setObjectName("modelManager.import.run")
        self.import_button.clicked.connect(self.run_import)
        f.addRow(self.import_button)
        self.import_cancel = QPushButton(tr("Cancel"))
        self.import_cancel.setObjectName("modelManager.import.cancel")
        self.import_cancel.clicked.connect(self.run_import_cancel)
        f.addRow(self.import_cancel)
        self.convert_button = QPushButton(tr("Convert pickle to safetensors"))
        self.convert_button.setObjectName("modelManager.import.convert")
        self.convert_button.clicked.connect(self.run_convert)
        f.addRow(self.convert_button)
        # installing the result is the user's own decision (R5.12): no automation id
        self.convert_approve = QPushButton(tr("Install converted model"))
        self.convert_approve.setProperty(HUMAN_ONLY, True)
        self.convert_approve.clicked.connect(self.run_convert_approve)
        self.convert_approve.setEnabled(False)
        f.addRow(self.convert_approve)
        self.convert_discard = QPushButton(tr("Discard converted file"))
        self.convert_discard.setObjectName("modelManager.import.convertDiscard")
        self.convert_discard.clicked.connect(self.run_convert_discard)
        self.convert_discard.setEnabled(False)
        f.addRow(self.convert_discard)
        self._convert_job: int | None = None
        self._conversion: dict[str, Any] | None = None
        self.import_result = QLabel("")
        self.import_result.setObjectName("modelManager.import.result")
        self.import_result.setTextFormat(Qt.TextFormat.PlainText)
        self.import_result.setWordWrap(True)
        f.addRow(self.import_result)
        scroll = QScrollArea()
        scroll.setObjectName("modelManager.import.form")
        scroll.setWidgetResizable(True)
        scroll.setWidget(form)
        scroll.setVisible(False)
        self.import_toggle.toggled.connect(scroll.setVisible)
        v.addWidget(scroll, 3)
        self.import_form = scroll
        self._import_job: int | None = None

    def _browse_import(self) -> None:
        name, _ = QFileDialog.getOpenFileName(self, tr("Browse…"), self.import_path.text())
        if name:
            self.import_path.setText(name)

    def _browse_folder(self) -> None:
        name = QFileDialog.getExistingDirectory(self, tr("Model folder…"), self.import_path.text())
        if name:
            self.import_path.setText(name)
            self.run_import_preview()

    def run_import_preview(self) -> None:
        """What a folder import would take and leave out (``models.package.preview``)."""
        path = self.import_path.text().strip()
        self.import_preview.setText("")
        if not path or not os.path.isdir(path):
            return

        def shown(reply: Any, _b: bytes | None) -> None:
            # a late answer about another path is not shown
            if self.import_path.text().strip() == path:
                self.import_preview.setText(preview_text(reply))

        def refused(message: str) -> None:
            self.import_preview.setText(message)

        self.engine.execute("models.package.preview", {"path": path}, on_reply=shown, on_error=refused)

    def params_import(self) -> dict[str, Any] | None:
        """The request of ``models.import``, or None while a mandatory field is empty."""
        values = {k: e.text().strip() for k, e in self.import_fields.items()}
        path = self.import_path.text().strip()
        store = self.import_store.currentData()
        mandatory = ("id", "revision", "family", "sourceUrl", "capability")
        if not path or store is None or not all(values[k] for k in mandatory):
            return None
        return {"path": path, "store": store, **{k: v for k, v in values.items() if v}}

    def run_import(self) -> None:
        params = self.params_import()
        if params is None:
            self.import_result.setText(
                tr(
                    "Fill in the file, the store, the id, the revision, the family, the source URL "
                    "and the capability first."
                )
            )
            return

        def done(reply: Any, _b: bytes | None) -> None:
            job = reply.get("job") if isinstance(reply, dict) else None
            self._import_job = job if isinstance(job, int) else None
            self.import_button.setEnabled(self._import_job is None)
            self.import_result.setText(tr("Copying and checking the file…"))
            self.run_downloads_refresh()

        def refused(message: str) -> None:
            self.import_result.setText(message)

        self.engine.execute("models.import", params, on_reply=done, on_error=refused)

    def run_import_cancel(self) -> None:
        if self._import_job is None:
            return
        self.engine.execute(
            "jobs.cancel",
            {"job": self._import_job},
            on_reply=lambda _r, _b: self.run_downloads_refresh(),
            on_error=self._failed,
        )

    def run_convert(self) -> None:
        path = self.import_path.text().strip()
        store = self.import_store.currentData()
        if not path or store is None:
            self.import_result.setText(tr("Choose the file and the store first."))
            return

        def started(reply: Any, _b: bytes | None) -> None:
            job = reply.get("job") if isinstance(reply, dict) else None
            self._convert_job = job if isinstance(job, int) else None
            self._conversion = {"store": store, "source": path}
            self.convert_button.setEnabled(self._convert_job is None)
            self.import_result.setText(tr("Scanning and converting the file…"))
            self.run_downloads_refresh()

        self.engine.execute(
            "models.convert", {"path": path, "store": store}, on_reply=started, on_error=self.import_result.setText
        )

    def _follow_convert(self, jobs: list[dict[str, Any]]) -> None:
        job = next((j for j in jobs if self._convert_job is not None and j.get("id") == self._convert_job), None)
        if job is None or not job.get("finished"):
            return
        self._convert_job = None
        self.convert_button.setEnabled(True)
        text, conversion = conversion_outcome(job)
        self.import_result.setText(text)
        if self._conversion is not None and conversion is not None:
            self._conversion["id"] = conversion
            self.convert_approve.setEnabled(True)
            self.convert_discard.setEnabled(True)

    def _end_conversion(self) -> None:
        self._conversion = None
        self.convert_approve.setEnabled(False)
        self.convert_discard.setEnabled(False)

    def _keep_original(self, path: str) -> bool:
        box = QMessageBox(self)
        box.setText(fmt("Keep the original file {path}?", path=path))
        box.setStandardButtons(QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No)
        box.setDefaultButton(QMessageBox.StandardButton.Yes)
        return box.exec() != QMessageBox.StandardButton.No

    def run_convert_approve(self) -> None:
        pending = self._conversion
        if pending is None or "id" not in pending:
            return
        values = {k: e.text().strip() for k, e in self.import_fields.items()}
        if not all(values[k] for k in ("id", "revision", "family", "sourceUrl", "capability")):
            self.import_result.setText(
                tr("Fill in the id, the revision, the family, the source URL and the capability first.")
            )
            return
        params = {k: v for k, v in values.items() if v and k != "expectedSha256"}
        params.update(conversion=pending["id"], store=pending["store"])
        source = str(pending["source"])

        def done(reply: Any, _b: bytes | None) -> None:
            text = import_outcome({"status": json.dumps(reply)})
            self.import_result.setText(text)
            results = reply.get("results") if isinstance(reply, dict) else None
            status = results[0].get("status") if isinstance(results, list) and results else None
            if status not in ("installed", "alreadyPresent"):
                return
            self._end_conversion()
            self.run_installed()
            if not self._keep_original(source):
                try:
                    os.remove(source)
                except OSError as exc:
                    self.import_result.setText(str(exc))

        self.engine.execute_human("models.convert.approve", params, on_reply=done, on_error=self.import_result.setText)

    def run_convert_discard(self) -> None:
        pending = self._conversion
        if pending is None or "id" not in pending:
            return

        def done(_r: Any, _b: bytes | None) -> None:
            self._end_conversion()
            self.import_result.setText(tr("Converted file discarded."))

        self.engine.execute(
            "models.convert.discard",
            {"conversion": pending["id"], "store": pending["store"]},
            on_reply=done,
            on_error=self._failed,
        )

    def _follow_import(self, jobs: list[dict[str, Any]]) -> None:
        """Says how the running import ended (its job in ``jobs.list``)."""
        job = next((j for j in jobs if self._import_job is not None and j.get("id") == self._import_job), None)
        if job is None or not job.get("finished"):
            return
        self._import_job = None
        self.import_button.setEnabled(True)
        self.import_result.setText(import_outcome(job))
        self.run_installed()
        self.run_licenses()

    def run_installed(self) -> None:
        self.engine.execute("models.installed", {}, on_reply=self._got_installed, on_error=self._failed)

    def _got_installed(self, reply: Any, _blob: bytes | None) -> None:
        r = reply if isinstance(reply, dict) else {}
        # one row per file: a file is what can be moved
        self._installed = [
            {"model": m, "file": f}
            for m in r.get("models", [])
            if isinstance(m, dict)
            for f in m.get("files", [])
            if isinstance(f, dict)
        ]
        self.installed_list.clear()
        for row in self._installed:
            m, f = row["model"], row["file"]
            stores = ", ".join(str(s) for s in f.get("stores", []))
            size = round(int(f.get("sizeBytes") or 0) / GIB, 2)
            line = f"{m.get('id', '')}  {f.get('fileName', '')}  {size} GB  {state_text(m.get('state'))}"
            self.installed_list.addItem(f"{line}  {stores}" if stores else line)
        self._fill_history_models(r.get("models", []))
        if not r.get("database"):
            self.installed_info.setText(tr("The list of installed models needs the PostgreSQL database."))
        elif not self._installed:
            self.installed_info.setText(tr("No models recorded yet."))
        else:
            self.installed_info.setText("")

    def run_card(self) -> None:
        m = self._picked_model()
        if m is None:
            self.status.setText(tr("Choose an installed model first."))
            return
        self.card = ModelCardDialog(self.engine, str(m.get("id", "")), self)
        self.card.show()

    def _confirm_delete(self, model: str, usage: dict[str, Any]) -> bool:
        lines = [fmt("Delete the model {model}? Files that other models use stay.", model=model)]
        modules = ", ".join(str(m) for m in usage.get("modules", []))
        if modules:
            lines.append(fmt("Permissions that will be withdrawn: {modules}", modules=modules))
        capabilities = ", ".join(str(c) for c in usage.get("capabilities", []))
        if capabilities:
            lines.append(fmt("Capability choices that will be cleared: {capabilities}", capabilities=capabilities))
        box = QMessageBox(self)
        box.setProperty(HUMAN_ONLY, True)
        box.setIcon(QMessageBox.Icon.Warning)
        box.setText("\n".join(lines))
        box.setStandardButtons(QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No)
        box.setDefaultButton(QMessageBox.StandardButton.No)
        return box.exec() == QMessageBox.StandardButton.Yes

    def _delete(self, key: str, deleted: Callable[[], None]) -> None:
        """Shows what goes with the model, then deletes it on the user's confirmation."""

        def done(_r: Any, _b: bytes | None) -> None:
            self.status.setText(tr("Model deleted."))
            deleted()

        def known(reply: Any, _b: bytes | None) -> None:
            if self._confirm_delete(key, reply if isinstance(reply, dict) else {}):
                self.engine.execute_human("models.remove", {"key": key}, on_reply=done, on_error=self._failed)

        self.engine.execute("models.usage", {"key": key}, on_reply=known, on_error=self._failed)

    def run_delete(self) -> None:
        row = self.installed_list.currentRow()
        if not 0 <= row < len(self._installed):
            self.status.setText(tr("Choose an installed model first."))
            return
        self._delete(str(self._installed[row]["model"].get("id", "")), self.run_installed)

    def delete_builtin(self) -> None:
        entry = self._builtin_entry()
        record = entry.get("record") if entry is not None else None
        if not isinstance(record, dict):
            return

        def deleted() -> None:
            self.run_builtin()
            self.run_installed()

        self._delete(str(record.get("id", "")), deleted)

    def _pick_installed(self, row: int) -> None:
        if not 0 <= row < len(self._installed):
            self._show_behaviour(None)
            self._show_lineage(None)
            return
        self._show_behaviour(self._installed[row]["model"])
        self._show_lineage(self._installed[row]["model"])
        f = self._installed[row]["file"]
        self.model_hash.setText(str(f.get("sha256", "")))
        roots = f.get("stores") or []
        for s in self._stores:
            if roots and s.get("root") == roots[0]:
                self.source.setCurrentIndex(self.source.findData(s.get("index")))

    def _build_history(self, tab: QWidget) -> None:
        """The state changes of one recorded model (``models.history``: when, from, to and why)."""
        v = QVBoxLayout(tab)
        self.history_model = QComboBox()
        self.history_model.setObjectName("modelManager.history.model")
        self.history_model.currentIndexChanged.connect(self.run_history)
        v.addWidget(self.history_model)
        self.history_list = QListWidget()
        self.history_list.setObjectName("modelManager.history.list")
        v.addWidget(self.history_list, 1)
        self.history_info = QLabel(tr("No models recorded yet."))
        self.history_info.setObjectName("modelManager.history.info")
        self.history_info.setWordWrap(True)
        v.addWidget(self.history_info)
        refresh = QPushButton(tr("Refresh"))
        refresh.setObjectName("modelManager.history.refresh")
        refresh.clicked.connect(self.run_installed)
        v.addWidget(refresh)
        self._history: list[dict[str, Any]] = []

    def _fill_history_models(self, models: Any) -> None:
        keys = [str(m.get("id", "")) for m in models if isinstance(m, dict) and m.get("id")]
        current = self.history_model.currentData()
        self.history_model.blockSignals(True)
        self.history_model.clear()
        for key in keys:
            self.history_model.addItem(key, key)
        if current in keys:
            self.history_model.setCurrentIndex(keys.index(current))
        self.history_model.blockSignals(False)
        if keys:
            self.run_history()
        else:
            self._history = []
            self.history_list.clear()

    def run_history(self, _index: int = 0) -> None:
        key = self.history_model.currentData()
        if not key:
            return
        self.engine.execute("models.history", {"key": str(key)}, on_reply=self._got_history, on_error=self._failed)

    def _got_history(self, reply: Any, _blob: bytes | None) -> None:
        r = reply if isinstance(reply, dict) else {}
        self._history = [e for e in r.get("events", []) if isinstance(e, dict)]
        self.history_list.clear()
        for e in self._history:
            when = datetime.fromtimestamp(int(e.get("at") or 0), tz=UTC).strftime("%Y-%m-%d %H:%M")
            before = state_text(e["fromState"]) if e.get("fromState") else "-"
            self.history_list.addItem(f"{when}  {before} > {state_text(e.get('toState'))}  {e.get('reason', '')}")
        if not r.get("database"):
            self.history_info.setText(tr("The history needs the PostgreSQL database."))
        elif not self._history:
            self.history_info.setText(tr("No state changes recorded yet."))
        else:
            self.history_info.setText("")

    def _build_settings(self, tab: QWidget) -> None:
        """What the user has set for the model manager, read only (``models.settings``)."""
        v = QVBoxLayout(tab)
        self.settings_list = QListWidget()
        self.settings_list.setObjectName("modelManager.settings.list")
        v.addWidget(self.settings_list, 1)
        self.settings_info = QLabel("")
        self.settings_info.setObjectName("modelManager.settings.info")
        self.settings_info.setWordWrap(True)
        v.addWidget(self.settings_info)
        self.content_rules = QLabel(
            "\n\n".join(
                (
                    tr("CFA4 offers no model, preset or workflow made for sexual images of minors, for undressing real people, or for intimate deepfakes without consent. A real person's voice or likeness may only be copied with their consent."),
                    tr("CFA4 cannot inspect the weights of a file you import and does not filter what a local model produces. You are responsible for its use and its licence terms."),
                )
            )
        )
        self.content_rules.setObjectName("modelManager.settings.contentRules")
        self.content_rules.setWordWrap(True)
        v.addWidget(self.content_rules)
        refresh = QPushButton(tr("Refresh"))
        refresh.setObjectName("modelManager.settings.refresh")
        refresh.clicked.connect(self.run_settings)
        v.addWidget(refresh)
        self._settings: list[str] = []

    def run_settings(self) -> None:
        self.engine.execute("models.settings", {}, on_reply=self._got_settings, on_error=self._failed)

    def _got_settings(self, reply: Any, _blob: bytes | None) -> None:
        r = reply if isinstance(reply, dict) else {}
        rows: list[str] = [f"{tr('Storage')}: {root}" for root in r.get("stores", [])]
        for a in r.get("acceptances", []):
            if not isinstance(a, dict):
                continue
            scope = a.get("scope")
            where = fmt("project {p}", p=scope["project"]) if isinstance(scope, dict) else tr("everywhere")
            rows.append(f"{tr('Accepted terms')}: {a.get('model', '')} ({where})")
        for c in r.get("choices", []):
            if isinstance(c, dict):
                rows.append(f"{c.get('capability', '')}: {c.get('model', '')} {c.get('revision', '')}".rstrip())
        for ra in r.get("runApprovals", []):
            if isinstance(ra, dict):
                rows.append(f"{tr('Run approved')}: {ra.get('model', '')} ({ra.get('module', '')})")
        self._settings = rows
        self.settings_list.clear()
        self.settings_list.addItems(rows)
        self.settings_info.setText("" if rows else tr("Nothing set yet."))

    def _build_downloads(self, tab: QWidget) -> None:
        """The download jobs of ``models.download`` (plan 6f, E2b): the lap only reads ``jobs.list`` and cancels with ``jobs.cancel``."""
        v = QVBoxLayout(tab)
        self.download_list = QListWidget()
        self.download_list.setObjectName("modelManager.downloads.list")
        v.addWidget(self.download_list, 1)
        row = QHBoxLayout()
        self.download_refresh = QPushButton(tr("Refresh"))
        self.download_refresh.setObjectName("modelManager.downloads.refresh")
        self.download_refresh.clicked.connect(self.run_downloads_refresh)
        self.download_cancel = QPushButton(tr("Cancel"))
        self.download_cancel.setObjectName("modelManager.downloads.cancel")
        self.download_cancel.clicked.connect(self.run_download_cancel)
        row.addWidget(self.download_refresh)
        row.addWidget(self.download_cancel)
        row.addStretch(1)
        v.addLayout(row)
        self._downloads: list[dict[str, Any]] = []
        self._build_licenses(v)
        self._timer = QTimer(self)
        self._timer.setInterval(2000)
        self._timer.timeout.connect(self.run_downloads_refresh)

    def _build_licenses(self, v: QVBoxLayout) -> None:
        """Downloads refused for want of a licence acceptance (plan 6j, E5e).

        Accepting is a human decision (R5.12): the button has no automation id and the control
        channel refuses to click or type into it and into its confirmation.
        """
        box = QGroupBox(tr("Licences waiting for acceptance"))
        lv = QVBoxLayout(box)
        self.license_list = QListWidget()
        self.license_list.setObjectName("modelManager.licenses.list")
        self.license_list.currentRowChanged.connect(self._show_license)
        lv.addWidget(self.license_list)
        self.license_details = QPlainTextEdit()
        self.license_details.setObjectName("modelManager.licenses.details")
        self.license_details.setReadOnly(True)
        lv.addWidget(self.license_details)
        note = QLabel(tr("These details come from the download request. CFA4 has not verified them."))
        note.setWordWrap(True)
        lv.addWidget(note)
        self.license_accept = QPushButton(tr("I accept"))
        self.license_accept.setProperty(HUMAN_ONLY, True)
        self.license_accept.setAutoDefault(False)
        self.license_accept.setEnabled(False)
        self.license_accept.clicked.connect(self._accept_license)
        lv.addWidget(self.license_accept)
        v.addWidget(box, 2)
        self._pending: list[dict[str, Any]] = []

    def run_licenses(self) -> None:
        self.engine.execute("models.license.pending", {}, on_reply=self._got_licenses, on_error=self._failed)

    def _got_licenses(self, reply: Any, _blob: bytes | None) -> None:
        entries = reply.get("entries") if isinstance(reply, dict) else None
        entries = [e for e in entries[:MAX_PENDING] if isinstance(e, dict)] if isinstance(entries, list) else []
        if entries == self._pending:
            return  # keep the selection and the scroll position of the text
        row = self.license_list.currentRow()
        keep = self._pending[row] if 0 <= row < len(self._pending) else None
        self._pending = entries
        self.license_list.clear()
        self.license_list.addItems([pending_title(e) for e in entries])
        if keep in entries:
            self.license_list.setCurrentRow(entries.index(keep))
        self._show_license(self.license_list.currentRow())

    def _show_license(self, row: int) -> None:
        known = 0 <= row < len(self._pending)
        self.license_details.setPlainText(pending_details(self._pending[row]) if known else "")
        self.license_accept.setEnabled(known)

    def _confirm_license(self, title: str) -> bool:
        box = QMessageBox(self)
        box.setProperty(HUMAN_ONLY, True)
        box.setWindowTitle(tr("Model Manager"))
        box.setTextFormat(Qt.TextFormat.PlainText)
        box.setText(fmt("Accept the terms of {model}?", model=title))
        box.setStandardButtons(QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No)
        box.setDefaultButton(QMessageBox.StandardButton.No)
        return box.exec() == QMessageBox.StandardButton.Yes

    def _accept_license(self) -> None:
        row = self.license_list.currentRow()
        if not 0 <= row < len(self._pending):
            return
        entry = self._pending[row]  # what the user read; the list may refresh while the question is open
        if not self._confirm_license(pending_title(entry)):
            return
        params: dict[str, Any] = {"record": _record(entry)}
        if isinstance(entry.get("project"), str):
            params["project"] = entry["project"]

        def done(_reply: Any, _b: bytes | None) -> None:
            self.status.setText(tr("Accepted. Send the download request again."))
            self.run_licenses()

        self.engine.execute_human("models.license.accept", params, on_reply=done, on_error=self._failed)

    def showEvent(self, event: Any) -> None:  # noqa: N802 (Qt override)
        super().showEvent(event)
        self._timer.start()

    def hideEvent(self, event: Any) -> None:  # noqa: N802 (Qt override)
        self._timer.stop()
        super().hideEvent(event)

    def run_downloads_refresh(self) -> None:
        self.engine.execute("jobs.list", {}, on_reply=self._got_downloads, on_error=self._failed)
        self.run_licenses()

    def _got_downloads(self, reply: Any, _blob: bytes | None) -> None:
        jobs = [j for j in (reply if isinstance(reply, list) else []) if isinstance(j, dict)]
        self._follow_import(jobs)
        self._follow_convert(jobs)
        self._downloads = [j for j in jobs if str(j.get("label", "")).startswith(DOWNLOAD_PREFIX)]
        keep = self.download_list.currentRow()
        self.download_list.clear()
        for j in self._downloads:
            result = j.get("result")
            error = result.get("error") if isinstance(result, dict) else None
            if error == "cancelled":
                state = tr("Cancelled")
            elif error:
                state = tr("Failed")
            elif j.get("finished"):
                state = tr("Done")
            else:
                state = tr("Running")
            pct = round(float(j.get("progress") or 0.0) * 100)
            self.download_list.addItem(f"{str(j.get('label', ''))[len(DOWNLOAD_PREFIX) :]}  {state}  {pct}%")
        if 0 <= keep < self.download_list.count():
            self.download_list.setCurrentRow(keep)

    def run_download_cancel(self) -> None:
        row = self.download_list.currentRow()
        if not 0 <= row < len(self._downloads):
            return
        job = self._downloads[row].get("id")
        if job is None or self._downloads[row].get("finished"):
            return
        self.engine.execute(
            "jobs.cancel", {"job": job}, on_reply=lambda _r, _b: self.run_downloads_refresh(), on_error=self._failed
        )

    def _browse_catalog(self) -> None:
        name, _ = QFileDialog.getOpenFileName(self, tr("Browse…"), "", "JSON (*.json)")
        if name:
            self.catalog_path.setText(name)

    def run_catalog_import(self) -> None:
        path = self.catalog_path.text().strip()
        if not path:
            return

        def done(reply: Any, _b: bytes | None) -> None:
            r = reply if isinstance(reply, dict) else {}
            self.status.setText(
                fmt("Catalog imported: {n} entries.", n=r.get("entries", 0))
                + (" " + str(r["note"]) if r.get("note") else "")
            )
            self.run_catalog_list()

        self.engine.execute("models.catalog.import", {"path": path}, on_reply=done, on_error=self._failed)

    def run_catalog_list(self) -> None:
        params: dict[str, Any] = {}
        if self.catalog_text.text().strip():
            params["text"] = self.catalog_text.text().strip()
        self.engine.execute("models.catalog.list", params, on_reply=self._got_catalog, on_error=self._failed)

    def _got_catalog(self, reply: Any, _blob: bytes | None) -> None:
        r = reply if isinstance(reply, dict) else {}
        self._catalog_rows = [e for e in r.get("entries", []) if isinstance(e, dict)]
        self.catalog_list.clear()
        if not r.get("imported"):
            self.catalog_info.setText(tr("No catalog imported yet."))
            return
        for e in self._catalog_rows:
            line = str(e.get("name", e.get("upstreamId", "")))
            lic = e.get("license")
            line += "  [" + (str(lic.get("id")) if isinstance(lic, dict) and lic.get("id") else "?") + "]"
            if e.get("stale"):
                line += "  \u26a0"
            self.catalog_list.addItem(line)
        self.catalog_info.setText(fmt("Catalog imported: {n} entries.", n=r.get("total", 0)))

    def _failed(self, message: str) -> None:
        self.status.setText(message)

    def refresh(self) -> None:
        self.engine.execute("models.stores", {}, on_reply=self._got_stores, on_error=self._failed)
        self.run_downloads_refresh()
        self.run_installed()
        self.run_builtin()
        self.run_resources()

    def _got_stores(self, reply: Any, _blob: bytes | None) -> None:
        reply = reply if isinstance(reply, dict) else {}
        self._stores = [s for s in reply.get("stores", []) if isinstance(s, dict)]
        self._suggested = reply.get("suggested") if isinstance(reply.get("suggested"), str) else None
        self.stores.clear()
        for box in (self.source, self.target, self.import_store):
            box.clear()
        for s in self._stores:
            free = s.get("freeBytes")
            label = str(s.get("root", ""))
            if isinstance(free, int):
                label += "  " + fmt("({free} GB free)", free=round(free / GIB, 1))
            if s.get("hardlinks") is False:
                label += "  " + tr(NO_HARDLINKS)
            self.stores.addItem(label)
            for box in (self.source, self.target, self.import_store):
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

        def done(reply: Any, _b: bytes | None) -> None:
            warn = isinstance(reply, dict) and reply.get("hardlinks") is False
            self.status.setText(tr(NO_HARDLINKS) if warn else tr("Model store added."))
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
            "resources": [self.resources_list.item(i).text() for i in range(self.resources_list.count())],
            "verdict": self.verdict.text(),
            "tab": self.tabs.currentIndex(),
            "pendingLicences": [pending_title(e) for e in self._pending],
            "downloads": [str(j.get("label", ""))[len(DOWNLOAD_PREFIX) :] for j in self._downloads],
            "catalogPath": self.catalog_path.text(),
            "catalogSearch": self.catalog_text.text(),
            "catalog": [str(e.get("upstreamId", "")) for e in self._catalog_rows],
            "installed": [str(r["model"].get("id", "")) for r in self._installed],
            "history": [f"{e.get('fromState') or ''}>{e.get('toState', '')}" for e in self._history],
            "settings": list(self._settings),
        }

    def set_ui_state(self, patch: dict[str, Any]) -> None:
        for key, widget in (("path", self.path), ("hash", self.model_hash), ("model", self.model)):
            if key in patch:
                widget.setText(str(patch[key]))
        for key, widget in (("catalogPath", self.catalog_path), ("catalogSearch", self.catalog_text)):
            if key in patch:
                widget.setText(str(patch[key]))
        if "tab" in patch:
            self.tabs.setCurrentIndex(int(patch["tab"]))
        for key, spin in (("ramGb", self.ram), ("vramGb", self.vram)):
            if key in patch:
                spin.setValue(float(patch[key]))
                self._typed.add(key)
        if "cpuCores" in patch:
            self.cores.setValue(int(patch["cpuCores"]))
            self._typed.add("cpuCores")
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
