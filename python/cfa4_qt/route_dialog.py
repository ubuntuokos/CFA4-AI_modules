"""Tools ▸ Feature Selector… (CFA4-MODEL-MANAGER-001 13.3 point 7, R4).

For every installed capability it shows which implementation would run on this machine and why the
others would not, and lets the user pin or exclude one. The dialog only calls
``models.catalog.list``, ``ai.route.explain`` and ``ai.route.prefer``: it examines no hardware or
file, runs and downloads nothing (AC-37). A capability nothing can serve stays in the list with the
reasons.

Every widget has an automation id (``featureSelector.*``) and the state is readable and settable as
JSON (``ui_state`` / ``set_ui_state``).
"""

from __future__ import annotations

from typing import Any

from PySide6.QtWidgets import (
    QDialog,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QListWidget,
    QPushButton,
    QVBoxLayout,
    QWidget,
)

from .i18n import fmt, tr


def code_text(code: str) -> str:
    """The reason code of a route candidate as words; an unknown one is shown as it is."""
    words = {
        "runnable": tr("Can run now"),
        "excluded": tr("Excluded by you"),
        "language_not_covered": tr("Does not cover the language"),
        "other_pinned": tr("Another one is pinned"),
        "model_blocked": tr("The model is blocked"),
        "model_needs_acceptance": tr("The model terms are not accepted yet"),
        "model_missing": tr("The model is not downloaded"),
        "no_validated_path": tr("No validated way to run it"),
        "invalid_paths": tr("The run settings in its manifest are invalid"),
        "does_not_fit": tr("Does not fit this machine"),
        "waiting": tr("Would wait for free resources"),
        "needs_approval": tr("Needs your approval"),
        "needs_approval_after_failure": tr("Needs your approval after a failure"),
    }
    return words.get(code, code)


class FeatureSelectorDialog(QDialog):
    def __init__(self, win: Any, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.win = win
        self.engine = win.engine
        self.setObjectName("dialog.featureSelector")
        self.setWindowTitle(tr("Feature Selector"))
        self.setModal(False)
        self.resize(720, 460)
        self._features: list[tuple[str, str]] = []  # (capability id, shown name)
        self._candidates: list[dict[str, Any]] = []
        self._pinned: str | None = None
        self._chosen: str | None = None
        self._asked = 0  # only the answer to the latest question is shown

        root = QVBoxLayout(self)
        row = QHBoxLayout()
        label = QLabel(tr("Language tag (empty: any):"))
        self.language = QLineEdit()
        self.language.setObjectName("featureSelector.language")
        self.language.setPlaceholderText("hu-HU")
        self.language.setMaxLength(128)
        self.language.editingFinished.connect(self.run_explain)
        label.setBuddy(self.language)
        row.addWidget(label)
        row.addWidget(self.language)
        row.addStretch(1)
        self.refresh_button = QPushButton(tr("Refresh"))
        self.refresh_button.setObjectName("featureSelector.refresh")
        self.refresh_button.clicked.connect(self.refresh)
        row.addWidget(self.refresh_button)
        root.addLayout(row)

        lists = QHBoxLayout()
        self.features = QListWidget()
        self.features.setObjectName("featureSelector.features")
        self.features.currentRowChanged.connect(lambda _row: self.run_explain())
        lists.addWidget(self.features, 1)
        self.candidates = QListWidget()
        self.candidates.setObjectName("featureSelector.candidates")
        self.candidates.setWordWrap(True)
        self.candidates.currentRowChanged.connect(lambda _row: self._update_buttons())
        lists.addWidget(self.candidates, 2)
        root.addLayout(lists, 1)

        self.verdict = QLabel("")
        self.verdict.setObjectName("featureSelector.verdict")
        self.verdict.setWordWrap(True)
        root.addWidget(self.verdict)
        self.skipped = QLabel("")
        self.skipped.setObjectName("featureSelector.skipped")
        self.skipped.setWordWrap(True)
        root.addWidget(self.skipped)
        self.status = QLabel("")
        self.status.setObjectName("featureSelector.status")
        self.status.setWordWrap(True)
        root.addWidget(self.status)

        buttons = QHBoxLayout()
        self.pin = QPushButton(tr("Pin"))
        self.pin.setObjectName("featureSelector.pin")
        self.pin.clicked.connect(lambda _c=False: self.run_prefer(exclude=False))
        self.exclude = QPushButton(tr("Exclude"))
        self.exclude.setObjectName("featureSelector.exclude")
        self.exclude.clicked.connect(lambda _c=False: self.run_prefer(exclude=True))
        self.clear = QPushButton(tr("Clear choices"))
        self.clear.setObjectName("featureSelector.clear")
        self.clear.clicked.connect(self.run_clear)
        close = QPushButton(tr("Close"))
        close.setObjectName("featureSelector.close")
        close.clicked.connect(self.close)
        for button in (self.pin, self.exclude, self.clear):
            buttons.addWidget(button)
        buttons.addStretch(1)
        buttons.addWidget(close)
        root.addLayout(buttons)
        self._update_buttons()

    # -- engine -----------------------------------------------------------

    def refresh(self) -> None:
        self.status.setText("")
        self.engine.execute("models.catalog.list", {}, on_reply=self._got_features, on_error=self._failed)

    def capability(self) -> str | None:
        row = self.features.currentRow()
        return self._features[row][0] if 0 <= row < len(self._features) else None

    def implementation(self) -> str | None:
        row = self.candidates.currentRow()
        if not 0 <= row < len(self._candidates):
            return None
        return str(self._candidates[row].get("implementation", "")) or None

    def run_explain(self) -> None:
        self._asked += 1
        asked = self._asked
        capability = self.capability()
        if capability is None:
            self._show_record({})
            return
        params: dict[str, Any] = {"capability": capability}
        if self.language.text().strip():
            params["language"] = self.language.text().strip()

        def done(reply: Any, _b: bytes | None) -> None:
            if asked == self._asked:
                self.status.setText("")
                self._show_record(reply if isinstance(reply, dict) else {})

        def failed(message: str) -> None:
            if asked == self._asked:
                self._show_record({})
                self._failed(message)

        self.engine.execute("ai.route.explain", params, on_reply=done, on_error=failed)

    def run_prefer(self, *, exclude: bool) -> None:
        capability, implementation = self.capability(), self.implementation()
        if capability is not None and implementation is not None:
            self._prefer({"capability": capability, "implementation": implementation, "exclude": exclude})

    def run_clear(self) -> None:
        capability = self.capability()
        if capability is not None:
            self._prefer({"capability": capability, "implementation": None})

    def _prefer(self, params: dict[str, Any]) -> None:
        self.engine.execute("ai.route.prefer", params, on_reply=lambda _r, _b: self.run_explain(), on_error=self._failed)

    def _failed(self, message: str) -> None:
        self.status.setText(message)

    # -- replies ----------------------------------------------------------

    def _got_features(self, reply: Any, _blob: bytes | None) -> None:
        r = reply if isinstance(reply, dict) else {}
        keep = self.capability()
        names: dict[str, str] = {}
        for row in r.get("installed", []):
            if isinstance(row, dict) and row.get("capability"):
                capability = str(row["capability"])
                names.setdefault(capability, str(row.get("name") or capability))
        self._features = sorted(names.items())
        self.features.blockSignals(True)
        self.features.clear()
        for capability, name in self._features:
            self.features.addItem(name if name == capability else f"{name}  [{capability}]")
        ids = [c for c, _ in self._features]
        self.features.setCurrentRow(ids.index(keep) if keep in ids else (0 if ids else -1))
        self.features.blockSignals(False)
        skipped = [s for s in r.get("skippedManifests", []) if isinstance(s, dict)]
        self.skipped.setText(fmt("Manifest files left out: {n}", n=len(skipped)) if skipped else "")
        self.skipped.setToolTip("\n".join(f"{s.get('file', '')}: {s.get('reason', '')}" for s in skipped))
        self.run_explain()

    def _show_record(self, record: dict[str, Any]) -> None:
        keep = self.implementation()
        self._candidates = [c for c in record.get("candidates", []) if isinstance(c, dict)]
        self._pinned = record.get("pinned") if isinstance(record.get("pinned"), str) else None
        self._chosen = record.get("chosen") if isinstance(record.get("chosen"), str) else None
        self.candidates.blockSignals(True)
        self.candidates.clear()
        for c in self._candidates:
            name = str(c.get("implementation", ""))
            line = f"{name} {c.get('version', '')}  —  {code_text(str(c.get('code', '')))}"
            if c.get("detail"):
                line += f": {c['detail']}"
            if name == self._pinned:
                line = "\U0001f4cc " + line
            if name == self._chosen:
                line = "\u2713 " + line
            self.candidates.addItem(line)
        names = [str(c.get("implementation", "")) for c in self._candidates]
        self.candidates.setCurrentRow(names.index(keep) if keep in names else (0 if names else -1))
        self.candidates.blockSignals(False)
        if not self._features:
            self.verdict.setText(tr("No features are installed yet."))
        elif self._chosen:
            self.verdict.setText(fmt("Would run: {name}", name=self._chosen))
        elif record:
            self.verdict.setText(tr("Nothing can run now; the list says why."))
        else:
            self.verdict.setText("")
        self._update_buttons()

    def _update_buttons(self) -> None:
        picked = self.implementation() is not None
        self.pin.setEnabled(picked)
        self.exclude.setEnabled(picked)
        self.clear.setEnabled(self.capability() is not None)

    # -- automation -------------------------------------------------------

    def ui_state(self) -> dict[str, Any]:
        return {
            "features": [c for c, _ in self._features],
            "capability": self.capability(),
            "language": self.language.text(),
            "candidates": [
                {"implementation": str(c.get("implementation", "")), "code": str(c.get("code", ""))}
                for c in self._candidates
            ],
            "implementation": self.implementation(),
            "pinned": self._pinned,
            "chosen": self._chosen,
            "verdict": self.verdict.text(),
        }

    def set_ui_state(self, patch: dict[str, Any]) -> None:
        if "language" in patch:
            self.language.setText(str(patch["language"]))
        ids = [c for c, _ in self._features]
        if patch.get("capability") in ids:
            self.features.setCurrentRow(ids.index(patch["capability"]))
        if "language" in patch:
            self.run_explain()
        names = [str(c.get("implementation", "")) for c in self._candidates]
        if patch.get("implementation") in names:
            self.candidates.setCurrentRow(names.index(patch["implementation"]))


def open_feature_selector(win: Any) -> FeatureSelectorDialog:
    """Shows the dialog (one per window)."""
    dlg = getattr(win, "feature_selector", None)
    if dlg is None:
        dlg = FeatureSelectorDialog(win, win)
        win.feature_selector = dlg
    dlg.refresh()
    dlg.show()
    dlg.raise_()
    dlg.activateWindow()
    return dlg
