"""Skill Manager window (CFA4-SKILLS-PLAN-001 S3-5, CFA4-DEV-NVIDIA-SKILLEVALUATOR-001 ch. P3).

The registry of imported agent skills: list, details, security findings, compatibility, report,
review queue, quarantine and harness installs. Everything goes through the engine's ``skill.*``
commands; the window never reads the registry itself and never runs anything from a skill.

A skill is hostile data: every text that comes from one is shown as plain text, cleaned of control
and direction characters, cut at a fixed length and wrapped in a direction isolate.

Activating, releasing, deleting and installing are the user's own decisions (R5.12): those buttons
and their confirmations have no automation id, the control channel refuses them, and they use
``engine.executeHuman``.
"""

from __future__ import annotations

import json
import unicodedata
from collections.abc import Callable
from typing import Any

from PySide6.QtCore import QDir, QItemSelectionModel, Qt, QTextBoundaryFinder
from PySide6.QtWidgets import (
    QAbstractItemView,
    QCheckBox,
    QComboBox,
    QDialog,
    QDialogButtonBox,
    QFileDialog,
    QHBoxLayout,
    QHeaderView,
    QInputDialog,
    QLabel,
    QLineEdit,
    QMessageBox,
    QPlainTextEdit,
    QPushButton,
    QSplitter,
    QTableWidget,
    QTableWidgetItem,
    QTabWidget,
    QVBoxLayout,
    QWidget,
)

from ..engine import EngineClient
from ..human_only import HUMAN_ONLY
from ..i18n import N_, TR, tr
from .skill_draft import DraftDialog

MAX_LINE_GRAPHEMES = 200
MAX_DOCUMENT = 200_000
MAX_TABLE_ROWS = 2000
ISOLATE = "\u2068{}\u2069"
STATES = (
    ("", N_("All")),
    ("imported", N_("Imported")),
    ("validated", N_("Validated")),
    ("reviewed", N_("Reviewed")),
    ("review", N_("Review queue")),
    ("approved", N_("Approved")),
    ("active", N_("Active")),
    ("disabled", N_("Disabled")),
    ("quarantined", N_("Quarantined")),
    ("blocked", N_("Blocked")),
    ("released", N_("Released")),
)
GATES = ("PASS", "WARN", "REVIEW", "BLOCK")
VERDICTS = (("APPROVE", N_("Approve")), ("CAUTION", N_("Caution")), ("REJECT", N_("Reject")))
# what to do next, by state (CFA4-SKILLS-PLAN-001 18.2/5)
NEXT_STEPS = {
    "imported": N_("Next step: press Review."),
    "validated": N_("Next step: press Review."),
    "reviewed": N_("Next step: press Evaluate gate."),
    "review": N_("Next step: a review is needed, press Review."),
    "released": N_("Next step: press Evaluate gate."),
    "approved": N_("Next step: press Activate."),
    "active": N_("The skill is active."),
    "disabled": N_("Next step: press Evaluate gate."),
    "quarantined": N_("Next step: press Release."),
    "blocked": N_("The gate blocked this skill."),
}
# CFA4-SKILLEVALUATOR-001 29.5 P3-A / SKILLS-PLAN SK-N5: said, whole, in every human decision
HUMAN_WARNING = N_("A skill is untrusted text and code. CFA4 never runs it. This decision is yours alone and is written to the audit log.")


def clean(value: Any, limit: int = MAX_LINE_GRAPHEMES) -> str:
    """One line of skill-origin text: NFC, no control, direction or zero-width characters, at most
    ``limit`` graphemes (a cut is marked)."""
    text = unicodedata.normalize("NFC", "" if value is None else str(value)[: limit * 8])
    text = "".join(" " if c in "\t\r\n" else c for c in text if c in "\t\r\n" or unicodedata.category(c) not in ("Cc", "Cf", "Cs", "Zl", "Zp"))
    finder = QTextBoundaryFinder(QTextBoundaryFinder.BoundaryType.Grapheme, text)
    end = 0
    for _ in range(limit):
        end = finder.toNextBoundary()
        if end < 0:
            return text
    # QTextBoundaryFinder counts UTF-16 units, Python counts code points
    units = text.encode("utf-16-le", "surrogatepass")
    head = units[: end * 2].decode("utf-16-le", "ignore")
    return head if len(head) == len(text) else head + "…"


def isolated(value: Any, limit: int = MAX_LINE_GRAPHEMES) -> str:
    return ISOLATE.format(clean(value, limit))


def error_text(message: str) -> str:
    """``CODE: detail`` from the engine: the translated text of the stable code, then the code and detail."""
    code, _, detail = message.partition(": ")
    if not code or not code.replace("_", "").isupper():
        return clean(message, 400)
    translated = TR.tr_ctx("skills.error", code)
    head = f"{translated} ({code})" if translated != code else code
    return f"{head}: {isolated(detail, 300)}" if detail else head


def _dict(value: Any) -> dict[str, Any]:
    return value if isinstance(value, dict) else {}


def _rows(value: Any) -> list[dict[str, Any]]:
    return [r for r in value if isinstance(r, dict)][:MAX_TABLE_ROWS] if isinstance(value, list) else []


def _origin(value: Any) -> str:
    """The report's origin object as ``key value`` pairs; empty fields are left out."""
    if not isinstance(value, dict):
        return isolated(value, 400)
    return ", ".join(f"{clean(k, 40)} {isolated(v, 400)}" for k, v in value.items() if v)


def _table(columns: list[str], name: str) -> QTableWidget:
    table = QTableWidget(0, len(columns))
    table.setObjectName(name)
    table.setHorizontalHeaderLabels(columns)
    table.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
    table.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
    table.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
    table.verticalHeader().setVisible(False)
    header = table.horizontalHeader()
    header.setSectionResizeMode(QHeaderView.ResizeMode.ResizeToContents)
    header.setStretchLastSection(True)
    return table


def _fill(table: QTableWidget, rows: list[list[str]]) -> None:
    table.setRowCount(len(rows))
    for r, row in enumerate(rows):
        for c, text in enumerate(row):
            table.setItem(r, c, QTableWidgetItem(text))  # items draw plain text; no tooltips (they autodetect HTML)


def _text_view(name: str) -> QPlainTextEdit:
    view = QPlainTextEdit()
    view.setObjectName(name)
    view.setReadOnly(True)
    return view


def visible(value: Any) -> str:
    """A file of a skill for the reviewer: plain text, and every control, direction or zero-width character shown
    as ``⟨U+XXXX⟩`` so nothing can hide from the person."""
    text = str(value)[:MAX_DOCUMENT]
    return "".join(c if c in "\t\n" or unicodedata.category(c) not in ("Cc", "Cf", "Cs", "Zl", "Zp") else f"⟨U+{ord(c):04X}⟩" for c in text)


def reason_label(item: str) -> str:
    code, _, finding = item.partition(":")
    if code == "ORIGIN_UNKNOWN":
        return tr("The origin of the skill is unknown")
    return f"{tr('High severity finding')}: {isolated(finding, 120)}" if code == "HIGH_FINDING" else isolated(item, 160)


class ReviewDialog(QDialog):
    """The person's review: the skill's files and findings as plain text, a verdict, a note and, for an approval,
    one tick for each reason the gate may be lifted for (D61). The whole window takes only the user's own input."""

    def __init__(self, facts: str, files: list[dict[str, Any]], report: dict[str, Any], parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.setProperty(HUMAN_ONLY, True)
        self.setWindowTitle(tr("Review skill"))
        self.resize(800, 600)
        box = QVBoxLayout(self)
        head = QLabel(f"{tr(HUMAN_WARNING)}\n\n{facts}")
        head.setTextFormat(Qt.TextFormat.PlainText)
        head.setWordWrap(True)
        box.addWidget(head)
        self.contents = _text_view("")
        parts: list[str] = []
        for f in files:
            body = f.get("text")
            shown = tr("(not a text file)") if body is None else visible(body)
            cut = f"\n{tr('(cut: the file is longer than shown)')}" if f.get("cut") else ""
            parts.append(f"=== {clean(f.get('path'), 300)} ===\n{shown}{cut}")
        findings = [f"{clean(f.get('severity'), 20)} {isolated(f.get('id'), 80)} {isolated(f.get('file'))}: {isolated(f.get('rationale'), 400)}" for f in _rows(report.get("findings"))]
        self.contents.setPlainText("\n\n".join([tr("Findings") + ":\n" + "\n".join(findings)] + parts))
        box.addWidget(self.contents, 1)
        self.ticks: dict[str, QCheckBox] = {}
        items = report.get("acknowledgeable")
        for item in [x for x in items if isinstance(x, str)][:200] if isinstance(items, list) else []:
            tick = QCheckBox(f"{tr('I accept')}: {reason_label(item)}".replace("&", "&&"))
            self.ticks[item] = tick
            box.addWidget(tick)
        self.verdict = QComboBox()
        self.verdict.addItem(tr("Choose a verdict"), "")
        for value, label in VERDICTS:
            self.verdict.addItem(tr(label), value)
        box.addWidget(self.verdict)
        self.note = QLineEdit()
        self.note.setMaxLength(2000)
        self.note.setPlaceholderText(tr("Note (required)"))
        box.addWidget(self.note)
        self.buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Ok | QDialogButtonBox.StandardButton.Cancel)
        self.buttons.accepted.connect(self.accept)
        self.buttons.rejected.connect(self.reject)
        box.addWidget(self.buttons)
        self.verdict.currentIndexChanged.connect(lambda _i: self._enable())
        self.note.textChanged.connect(lambda _t: self._enable())
        self._enable()

    def _enable(self) -> None:
        approve = self.verdict.currentData() == "APPROVE"
        for tick in self.ticks.values():
            tick.setEnabled(approve)
        self.buttons.button(QDialogButtonBox.StandardButton.Ok).setEnabled(bool(self.verdict.currentData()) and bool(self.note.text().strip()))

    def answer(self) -> dict[str, Any]:
        verdict = self.verdict.currentData()
        params: dict[str, Any] = {"verdict": verdict, "note": self.note.text().strip(), "confirm": True}
        accepted = [item for item, tick in self.ticks.items() if tick.isChecked()] if verdict == "APPROVE" else []
        if accepted:
            params["acknowledge"] = accepted
        return params


class SkillsDialog(QDialog):
    def __init__(self, engine: EngineClient, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.engine = engine
        self.setObjectName("dialog.skills")
        self.setWindowTitle(tr("Skill Manager"))
        self.resize(1000, 640)
        self._skills: list[dict[str, Any]] = []
        self._selected = ""  # the full input_sha256, only while exactly one skill is chosen
        self._chosen: list[str] = []  # every chosen skill, in the order of the list
        self._report: dict[str, Any] = {}
        self._installs: list[dict[str, Any]] = []
        self._busy = 0

        root = QVBoxLayout(self)
        bar = QHBoxLayout()
        self.import_file = self._button(bar, tr("Import File…"), "skills.import", self._import_file)
        self.import_folder = self._button(bar, tr("Import Folder…"), "skills.importFolder", self._import_folder)
        self.state_filter = QComboBox()
        self.state_filter.setObjectName("skills.filter.state")
        for value, label in STATES:
            self.state_filter.addItem(tr(label), value)
        self.gate_filter = QComboBox()
        self.gate_filter.setObjectName("skills.filter.gate")
        self.gate_filter.addItem(tr("All"), "")
        for gate in GATES:
            self.gate_filter.addItem(gate, gate)
        self.search = QLineEdit()
        self.search.setObjectName("skills.filter.text")
        self.search.setPlaceholderText(tr("Search"))
        self.search.setMaxLength(200)
        self.state_filter.currentIndexChanged.connect(lambda _i: self.refresh())
        self.gate_filter.currentIndexChanged.connect(lambda _i: self.refresh())
        self.search.returnPressed.connect(self.refresh)
        for widget in (self.state_filter, self.gate_filter, self.search):
            bar.addWidget(widget)
        self._button(bar, tr("Refresh"), "skills.refresh", self.refresh)
        root.addLayout(bar)

        make = QHBoxLayout()
        self.new_button = self._button(make, tr("New skill…"), "skills.new", lambda: self._draft({}))
        self.modify_button = self._button(make, tr("Modify…"), "skills.modify", lambda: self._draft({"from": [self._selected]}))
        self.merge_button = self._button(make, tr("Merge…"), "skills.merge", lambda: self._draft({"from": list(self._chosen)}))
        self.drafts_button = self._button(make, tr("Drafts…"), "skills.drafts", self._drafts)
        make.addStretch(1)
        root.addLayout(make)

        split = QSplitter(Qt.Orientation.Horizontal)
        self.table = _table([tr("Name"), "ID", tr("State"), tr("Imported")], "skills.list")
        self.table.setSelectionMode(QAbstractItemView.SelectionMode.ExtendedSelection)
        self.table.itemSelectionChanged.connect(self._selection_changed)
        split.addWidget(self.table)

        self.tabs = QTabWidget()
        self.tabs.setObjectName("skills.detail.tabs")
        self.overview = _text_view("skills.detail.overview")
        self.findings = _table([tr("Severity"), tr("Finding"), tr("File"), tr("Details")], "skills.detail.findings")
        self.compat = _table([tr("Harness"), tr("Status"), tr("Details")], "skills.detail.compat")
        self.report_view = _text_view("skills.detail.report")
        installs = QWidget()
        iv = QVBoxLayout(installs)
        self.installs = _table([tr("Status"), tr("Folder")], "skills.detail.installs")
        iv.addWidget(self.installs)
        ib = QHBoxLayout()
        self.install_button = self._human_button(ib, tr("Install…"), self._install)
        self.uninstall_button = self._button(ib, tr("Uninstall…"), "skills.uninstall", self._uninstall)
        ib.addStretch(1)
        iv.addLayout(ib)
        for page, title in (
            (self.overview, tr("Overview")),
            (self.findings, tr("Security")),
            (self.compat, tr("Compatibility")),
            (self.report_view, tr("Report")),
            (installs, tr("Installs")),
        ):
            self.tabs.addTab(page, title)
        split.addWidget(self.tabs)
        split.setStretchFactor(1, 2)
        split.setSizes([430, 570])
        root.addWidget(split, 1)

        actions = QHBoxLayout()
        self.validate_button = self._button(actions, tr("Validate"), "skills.validate", lambda: self._run("skill.validate"))
        self.scan_button = self._button(actions, tr("Scan"), "skills.scan", lambda: self._run("skill.scan"))
        self.gate_button = self._button(actions, tr("Evaluate gate"), "skills.gate", lambda: self._run("skill.gate"))
        self.deactivate_button = self._button(actions, tr("Deactivate"), "skills.deactivate", lambda: self._run("skill.deactivate"))
        self.quarantine_button = self._button(actions, tr("Quarantine…"), "skills.quarantine", self._quarantine)
        actions.addStretch(1)
        self.review_button = self._human_button(actions, tr("Review…"), self._review)
        self.activate_button = self._human_button(actions, tr("Activate…"), self._activate)
        self.release_button = self._human_button(actions, tr("Release…"), self._release)
        self.delete_button = self._human_button(actions, tr("Delete…"), lambda: self._decide("skill.delete", tr("Delete this skill and its reports? This cannot be undone.")))
        root.addLayout(actions)

        self.status = QLabel()
        self.status.setObjectName("skills.status")
        self.status.setTextFormat(Qt.TextFormat.PlainText)
        self.status.setWordWrap(True)
        root.addWidget(self.status)
        self._enable()
        self.refresh()

    # ----- widgets -----
    def _button(self, row: QHBoxLayout, text: str, name: str, action: Callable[[], None]) -> QPushButton:
        button = QPushButton(text)
        button.setObjectName(name)
        button.setAutoDefault(False)
        button.clicked.connect(lambda _c=False: action())
        row.addWidget(button)
        return button

    def _human_button(self, row: QHBoxLayout, text: str, action: Callable[[], None]) -> QPushButton:
        """A button only the user's own gesture may press: marked, and without an automation id."""
        button = self._button(row, text, "", action)
        button.setProperty(HUMAN_ONLY, True)
        return button

    # ----- engine -----
    def _call(
        self,
        command: str,
        params: dict[str, Any],
        then: Callable[[dict[str, Any]], None],
        *,
        human: bool = False,
        or_else: Callable[[str], None] | None = None,
    ) -> None:
        self._busy += 1
        self.status.setText(tr("Working…"))
        self._enable()

        def reply(result: Any, _blob: bytes | None) -> None:
            self._busy -= 1
            self.status.clear()
            self._enable()
            then(_dict(result))

        def failed(message: str) -> None:
            self._busy -= 1
            self.status.setText(error_text(message))
            self._enable()
            if or_else:
                or_else(message)

        run = self.engine.execute_human if human else self.engine.execute
        run(command, params, on_reply=reply, on_error=failed)

    def refresh(self) -> None:
        params: dict[str, Any] = {}
        for key, value in (("state", self.state_filter.currentData()), ("gate", self.gate_filter.currentData()), ("text", self.search.text().strip())):
            if value:
                params[key] = value
        self._call("skill.list", params, self._got_list)

    def _got_list(self, result: dict[str, Any]) -> None:
        keep = list(self._chosen)
        self._skills = _rows(result.get("skills"))
        self.table.blockSignals(True)
        self.table.clearSelection()
        _fill(
            self.table,
            [
                [isolated(s.get("name")), clean(s.get("input_sha256"), 12).rstrip("…"), self._state_label(s.get("state")), clean(s.get("imported_at"), 40)]
                for s in self._skills
            ],
        )
        model = self.table.selectionModel()
        for i, s in enumerate(self._skills):
            if s.get("input_sha256") in keep:
                model.select(self.table.model().index(i, 0), QItemSelectionModel.SelectionFlag.Select | QItemSelectionModel.SelectionFlag.Rows)
                if len(keep) == 1:
                    self.table.setCurrentIndex(self.table.model().index(i, 0))
        self.table.blockSignals(False)
        if not self._skills:
            self.status.setText(tr("No skills. Import a skill file or folder."))
        self._selection_changed()

    def _state_label(self, state: Any) -> str:
        return next((tr(label) for value, label in STATES if value and value == state), clean(state, 40))

    def _selection_changed(self) -> None:
        rows = sorted(i.row() for i in self.table.selectionModel().selectedRows())
        self._chosen = [str(self._skills[r].get("input_sha256") or "") for r in rows if 0 <= r < len(self._skills)]
        self._selected = self._chosen[0] if len(self._chosen) == 1 else ""
        self._report, self._installs = {}, []
        self._show()
        self._enable()
        if self._selected:
            self._load(self._selected)

    def _load(self, skill: str) -> None:
        def got(result: dict[str, Any]) -> None:
            if skill != self._selected:
                return  # another skill was selected while this one loaded
            self._report = _dict(result.get("report"))
            self._installs = _rows(result.get("installs"))
            self._show()
            self._enable()

        self._call("skill.report", {"id": skill}, got)

    # ----- details -----
    def _skill(self) -> dict[str, Any]:
        return next((s for s in self._skills if s.get("input_sha256") == self._selected), {})

    def _show(self) -> None:
        report = self._report
        self.overview.setPlainText(self._overview_text())
        _fill(
            self.findings,
            [
                [
                    clean(f.get("severity"), 20),
                    isolated(f.get("id"), 80),
                    isolated(f.get("file")) + (f":{int(f['line'])}" if isinstance(f.get("line"), int) else ""),
                    isolated(f.get("rationale"), 400),
                ]
                for f in _rows(report.get("findings"))
            ],
        )
        _fill(
            self.compat,
            [[isolated(h.get("harness") or h.get("name"), 80), clean(h.get("status"), 40), isolated(h.get("detail") or h.get("note"), 400)] for h in _rows(report.get("harness"))],
        )
        self.report_view.setPlainText(json.dumps(report, indent=2, ensure_ascii=True, sort_keys=True)[:MAX_DOCUMENT] if report else "")
        _fill(self.installs, [[clean(i.get("status"), 20), isolated(i.get("target"), 400)] for i in self._installs])

    def _overview_text(self) -> str:
        if not self._selected:
            return ""
        report, skill = self._report, self._skill()
        name = str(skill.get("name") or "")
        lines = [
            f"{tr('Name')}: {isolated(name)}",
            # the exact code points, so a look-alike or a missing glyph can be told apart
            f"{tr('Exact name')}: {name[:MAX_LINE_GRAPHEMES].encode('unicode_escape').decode('ascii')}",
            f"ID: {clean(self._selected, 64)}",
            f"{tr('State')}: {self._state_label(skill.get('state'))}",
        ]
        step = NEXT_STEPS.get(str(skill.get("state")))
        if step:
            lines.insert(0, tr(step))
        if skill.get("state") == "blocked" and report.get("override_allowed") is False:
            lines.insert(1, tr("The current rules do not allow activating a blocked skill."))
        if not report:
            return "\n".join(lines)
        lines += [
            f"{tr('Quality gate')}: {clean(report.get('gate'), 20)}",
            f"{tr('Report')}: {clean(report.get('report_id'), 40)}",
            f"{tr('Policy version')}: {clean(report.get('policy_version'), 40)}",
            f"{tr('Origin')}: {_origin(report.get('origin'))}",
            f"{tr('Coverage')}: {clean(report.get('coverage'), 20)}",
        ]
        lines += [f"{clean(c.get('name'), 80)}: {clean(c.get('status'), 20)}" for c in _rows(report.get("mandatory_checks"))]
        lines.append(tr("The report shows the skill as it was when the report was made; evaluating the gate makes a new one."))
        review = _dict(report.get("review"))
        if review:
            lines.append(f"{tr('Reviewed')}: {clean(review.get('verdict'), 40)} ({isolated(review.get('reviewer'), 80)}) {isolated(review.get('note'), 400)}")
        notes = report.get("notes")
        if isinstance(notes, list):
            lines += [f"{tr('Note')}: {clean(n)}" for n in notes[:50]]
        lines += self._previous_lines()
        return "\n".join(lines)

    def _previous_lines(self) -> list[str]:
        """What changed since the earlier version of the same name (CFA4-SKILLS-PLAN-001 13.5)."""
        old = _dict(self._report.get("previous"))
        if not old:
            return []
        lines = ["", tr("Changes since the previous version:"), f"  ID: {clean(old.get('input_sha256'), 64)} ({self._state_label(old.get('state'))})"]
        for title, key in ((tr("Files"), "files"), (tr("Allowed tools"), "allowed_tools"), (tr("Findings"), "findings")):
            for kind, values in _dict(old.get(key)).items():
                if isinstance(values, list) and values:
                    shown = ", ".join(isolated(v if not isinstance(v, dict) else v.get("id"), 120) for v in values[:20])
                    lines.append(f"  {title} {clean(kind, 20)} ({len(values)}): {shown}")
        executables = old.get("new_executables")
        if isinstance(executables, list) and executables:
            lines.append(f"  {tr('New executables')}: " + ", ".join(isolated(v, 120) for v in executables[:20]))
        return lines

    def _enable(self) -> None:
        idle = self._busy == 0
        chosen = idle and bool(self._selected)
        state = self._skill().get("state")
        self.modify_button.setEnabled(chosen)
        self.merge_button.setEnabled(idle and 2 <= len(self._chosen) <= 20)
        for button in (self.new_button, self.drafts_button, self.import_file, self.import_folder):
            button.setEnabled(idle)
        for button in (self.validate_button, self.scan_button, self.gate_button, self.quarantine_button, self.delete_button, self.install_button, self.review_button):
            button.setEnabled(chosen)
        self.deactivate_button.setEnabled(chosen and state == "active")
        self.release_button.setEnabled(chosen and state == "quarantined")
        overridable = state == "blocked" and self._report.get("override_allowed") is not False
        self.activate_button.setEnabled(chosen and bool(self._report) and (state == "approved" or overridable))  # what lifecycle.activate accepts
        self.uninstall_button.setEnabled(chosen and bool(self._installs))

    # ----- actions -----
    def _import_file(self) -> None:
        path, _ = QFileDialog.getOpenFileName(self, tr("Import File…"))
        self._import(path)

    def _import_folder(self) -> None:
        self._import(QFileDialog.getExistingDirectory(self, tr("Import Folder…")))

    def _import(self, path: str) -> None:
        if not path:
            return
        origin, ok = QInputDialog.getText(self, tr("Skill Manager"), tr("Where does it come from? (optional)"))
        if not ok:
            return
        params: dict[str, Any] = {"path": path}
        if origin.strip():
            params["origin"] = origin.strip()[:2000]
        self._call("skill.import", params, lambda _r: self.refresh())

    # ----- drafts -----
    def _draft(self, params: dict[str, Any]) -> None:
        """Make or reopen a draft and edit it; saving imports it like any other skill."""

        def opened(info: dict[str, Any]) -> None:
            dialog = self._edit_draft(info)
            if dialog.save:
                self._save_draft(str(info.get("draft") or ""), str(info.get("path") or ""))
            elif not dialog.discarded:
                self.status.setText(tr("The draft is kept: press Drafts to continue."))

        self._call("skill.draft", params, opened)

    def _edit_draft(self, info: dict[str, Any]) -> DraftDialog:
        dialog = DraftDialog(info, self)
        dialog.exec()
        return dialog

    def _save_draft(self, draft: str, path: str) -> None:
        def imported(result: dict[str, Any]) -> None:
            self._chosen = [str(result.get("input_sha256") or "")]
            self.refresh()

        def failed(message: str) -> None:
            self.status.setText(f"{error_text(message)}. {tr('The draft is kept: press Drafts to continue.')}")

        self._call("skill.import", {"path": path}, imported, or_else=failed)

    def _drafts(self) -> None:
        def listed(result: dict[str, Any]) -> None:
            rows = _rows(result.get("drafts"))
            if not rows:
                self.status.setText(tr("There are no drafts."))
                return
            labels = [f"{i + 1}. {isolated(r.get('name'), 80)} ({clean(r.get('draft'), 16)})" for i, r in enumerate(rows)]
            picked, ok = QInputDialog.getItem(self, tr("Skill Manager"), tr("Continue a draft:"), labels, 0, False)
            if ok and picked in labels:
                self._draft({"draft": str(rows[labels.index(picked)].get("draft") or "")})

        self._call("skill.drafts", {}, listed)

    def _run(self, command: str, extra: dict[str, Any] | None = None) -> None:
        if self._selected:
            self._call(command, {"id": self._selected, **(extra or {})}, lambda _r: self.refresh())

    def _quarantine(self) -> None:
        reason, ok = QInputDialog.getText(self, tr("Skill Manager"), tr("Reason for quarantine:"))
        if ok and reason.strip():
            self._run("skill.quarantine", {"reason": reason.strip()[:2000]})

    def _facts(self) -> str:
        """The identifiers every human decision shows, untranslated."""
        report = self._report
        lines = [
            f"{tr('Name')}: {isolated(self._skill().get('name'))}",
            f"ID: {clean(self._selected, 12).rstrip('…')}",
            f"{tr('Report')}: {clean(report.get('report_id'), 40)}",
            f"{tr('Policy version')}: {clean(report.get('policy_version'), 40)}",
            f"{tr('Quality gate')}: {clean(report.get('gate'), 20)}",
        ]
        return "\n".join(lines + self._previous_lines())

    def _confirm(self, question: str, details: str) -> bool:
        box = QMessageBox(self)
        box.setProperty(HUMAN_ONLY, True)
        box.setWindowTitle(tr("Skill Manager"))
        box.setTextFormat(Qt.TextFormat.PlainText)
        box.setText(question)
        box.setInformativeText(f"{tr(HUMAN_WARNING)}\n\n{details}")
        box.setStandardButtons(QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No)
        box.setDefaultButton(QMessageBox.StandardButton.No)
        return box.exec() == QMessageBox.StandardButton.Yes

    def _override_reason(self) -> str | None:
        """Why the user activates against the gate; None when cancelled."""
        box = QInputDialog(self)
        box.setProperty(HUMAN_ONLY, True)
        box.setWindowTitle(tr("Skill Manager"))
        box.setLabelText(tr("The gate did not pass. Give the reason for overriding it:"))
        if box.exec() != QDialog.DialogCode.Accepted:
            return None
        return box.textValue().strip()[:2000] or None

    def _activate(self) -> None:
        skill = self._selected  # what the user sees; the list may refresh while a question is open
        if not skill or not self._report:
            return
        params: dict[str, Any] = {"id": skill, "confirm": True}
        if self._report.get("gate") not in ("PASS", "WARN"):
            reason = self._override_reason()
            if reason is None:
                return
            params["override_reason"] = reason
        if self._confirm(tr("Activate this skill?"), self._facts()):
            self._call("skill.activate", params, lambda _r: self.refresh(), human=True)

    def _decide(self, command: str, question: str) -> None:
        skill = self._selected
        if skill and self._confirm(question, self._facts()):
            self._call(command, {"id": skill, "confirm": True}, lambda _r: self.refresh(), human=True)

    def _show_gate(self, result: dict[str, Any]) -> None:
        """After the gate: reload, then say the result and the next step."""
        self.refresh()
        step = NEXT_STEPS.get(str(result.get("state")))
        text = f"{tr('Quality gate')}: {clean(result.get('gate'), 20)}"
        self.status.setText(f"{text}. {tr(step)}" if step else text)

    def _release(self) -> None:
        """Out of quarantine, then straight through the gate again; nothing becomes active by itself."""
        skill = self._selected
        if not skill or not self._confirm(tr("Release this skill from quarantine?"), self._facts()):
            return

        def released(_result: dict[str, Any]) -> None:
            self._call("skill.gate", {"id": skill}, self._show_gate)

        self._call("skill.release", {"id": skill, "confirm": True}, released, human=True)

    def _review(self) -> None:
        """Run whatever check is still missing, show the files, record the person's review, evaluate the gate."""
        skill = self._selected
        if not skill:
            return
        done = {str(c.get("name")) for c in _rows(self._report.get("mandatory_checks")) if c.get("status") == "done"}
        steps: list[tuple[str, dict[str, Any]]] = []
        if not {"validation", "compat"} <= done:
            steps.append(("skill.validate", {"id": skill, "mode": "full"}))
        if "scan" not in done:
            steps.append(("skill.scan", {"id": skill}))
        failures: list[str] = []

        def advance(_result: dict[str, Any] | None = None) -> None:
            if steps:
                command, params = steps.pop(0)
                self._call(command, params, advance, or_else=failed)
            else:
                self._call("skill.files", {"id": skill}, shown)

        def failed(message: str) -> None:
            # a missing scanner must not hide the files; the gate stays incomplete and the reason is shown
            failures.append(message)
            advance()

        def shown(result: dict[str, Any]) -> None:
            if failures:
                self.status.setText(error_text(failures[0]))
            if skill != self._selected:
                return
            answer = self._ask_review(_rows(result.get("files")), _dict(result.get("report")))
            if answer is None:
                return

            def reviewed(_result: dict[str, Any]) -> None:
                self._call("skill.gate", {"id": skill}, self._show_gate, or_else=lambda _m: None)

            state = self._skill().get("state")
            # the gate may not be run on an active or quarantined skill: the review is recorded, nothing else moves
            after = (lambda _r: self.refresh()) if state in ("active", "quarantined") else reviewed
            self._call("skill.review", {"id": skill, **answer}, after, human=True)

        advance()

    def _ask_review(self, files: list[dict[str, Any]], report: dict[str, Any]) -> dict[str, Any] | None:
        facts = f"{tr('Name')}: {isolated(self._skill().get('name'))}\nID: {clean(self._selected, 12).rstrip('…')}"
        dialog = ReviewDialog(facts, files, report, self)
        if dialog.exec() != QDialog.DialogCode.Accepted:
            return None
        return dialog.answer()

    def _install(self) -> None:
        skill = self._selected
        if not skill:
            return
        params: dict[str, Any] = {"id": skill, "scope": "user"}
        choices = [tr("User folder"), tr("Project folder")]
        picker = QInputDialog(self)
        picker.setProperty(HUMAN_ONLY, True)
        picker.setWindowTitle(tr("Skill Manager"))
        picker.setLabelText(tr("Install for Claude Code into:"))
        picker.setComboBoxItems(choices)
        if picker.exec() != QDialog.DialogCode.Accepted:
            return
        if picker.textValue() == choices[1]:
            folder = QFileDialog.getExistingDirectory(self, tr("Project folder"))
            if not folder:
                return
            params.update(scope="project", project_dir=folder)

        def planned(plan: dict[str, Any]) -> None:
            template = TR.tr_ctx("skills.install", "Install the skill {name} into {target}?")
            question = template.replace("{name}", isolated(plan.get("name"), 80)).replace("{target}", isolated(plan.get("target"), 400))
            if skill == self._selected and self._confirm(question, self._facts()):
                self._call("skill.harness.install", {**params, "dry_run": False, "confirm": True}, lambda _r: self.refresh(), human=True)

        self._call("skill.harness.install", params, planned, human=True)  # a dry run: writes nothing

    def _uninstall(self) -> None:
        skill = self._selected
        row = self.installs.currentRow()
        if not skill or not self._installs:
            return
        target = str(self._installs[row if 0 <= row < len(self._installs) else 0].get("target") or "")
        folder = target.replace("\\", "/")
        marker = "/.claude/skills/"
        if marker not in folder:
            self.status.setText(error_text(f"UNINSTALL_NOT_OURS: {target}"))
            return
        params: dict[str, Any] = {"id": skill, "scope": "user"}
        home = folder.split(marker, 1)[0]
        if home != QDir.homePath():
            params.update(scope="project", project_dir=home)
        template = TR.tr_ctx("skills.install", "Remove the skill {name} from {target}?")
        question = template.replace("{name}", isolated(self._skill().get("name"), 80)).replace("{target}", isolated(target, 400))
        answer = QMessageBox(QMessageBox.Icon.Question, tr("Skill Manager"), question, QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No, self)
        answer.setTextFormat(Qt.TextFormat.PlainText)
        if answer.exec() == QMessageBox.StandardButton.Yes:
            self._call("skill.harness.uninstall", {**params, "dry_run": False, "confirm": True}, lambda _r: self.refresh())


def open_skills(parent: QWidget, engine: EngineClient) -> SkillsDialog:
    dialog = SkillsDialog(engine, parent)
    dialog.show()
    return dialog
