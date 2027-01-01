"""Download and allow one built-in model (CFA4-MODEL-MANAGER-001 1.6, 16.2/4).

One window over ``models.builtin.list``: what the model is, where it comes from, its licence, and one
button for the missing step. Accepting the licence and allowing the model to run are human decisions
(R5.12): they go through ``execute_human`` and their buttons have no automation id.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from PySide6.QtCore import Qt, QTimer
from PySide6.QtWidgets import QDialog, QDialogButtonBox, QLabel, QPushButton, QVBoxLayout, QWidget

from .human_only import HUMAN_ONLY
from .i18n import fmt, tr

LIST = "models.builtin.list"


def find_entry(reply: Any, module: str, model: str | None = None) -> dict[str, Any] | None:
    """The entry of ``models.builtin.list`` for a module; Whisper has one per size (``selected``)."""
    entries = reply.get("entries") if isinstance(reply, dict) else None
    for e in entries if isinstance(entries, list) else []:
        if not isinstance(e, dict) or e.get("module") != module:
            continue
        if model is not None and e.get("id") != model:
            continue
        if model is None and e.get("selected") is False:
            continue
        return e
    return None


def ready(entry: dict[str, Any]) -> bool:
    return all(entry.get(k) is True for k in ("installed", "accepted", "approved"))


class ModelGateDialog(QDialog):
    def __init__(self, engine: Any, module: str, model: str | None = None, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.engine = engine
        self.module = module
        self.model = model
        self.entry: dict[str, Any] = {}
        self._job: int | None = None
        self.setObjectName("modelGate")
        self.setWindowTitle(tr("Model"))
        layout = QVBoxLayout(self)
        self.info = QLabel("")
        self.info.setObjectName("modelGate.info")
        self.info.setWordWrap(True)
        self.info.setOpenExternalLinks(True)
        self.info.setTextInteractionFlags(Qt.TextInteractionFlag.TextBrowserInteraction)
        layout.addWidget(self.info)
        self.status = QLabel("")
        self.status.setObjectName("modelGate.status")
        self.status.setWordWrap(True)
        layout.addWidget(self.status)
        self.action = QPushButton("")  # no object name: automation must not reach it (R5.12)
        self.action.setProperty(HUMAN_ONLY, True)
        self.action.clicked.connect(self.run_action)
        self.action.setVisible(False)
        layout.addWidget(self.action)
        buttons = QDialogButtonBox(QDialogButtonBox.StandardButton.Close)
        buttons.rejected.connect(self.reject)
        self.close_button = buttons.button(QDialogButtonBox.StandardButton.Close)
        layout.addWidget(buttons)
        self._poll = QTimer(self)
        self._poll.setInterval(500)
        self._poll.timeout.connect(self._poll_job)
        self.refresh()

    def refresh(self) -> None:
        self.engine.execute(LIST, {}, on_reply=self._got_list, on_error=self.status.setText)

    def _got_list(self, reply: Any, _b: bytes | None = None) -> None:
        entry = find_entry(reply, self.module, self.model)
        if entry is None:
            self.status.setText(tr("This model is not known."))
            return
        self.entry = entry
        self._show()

    def _show(self) -> None:
        e = self.entry
        size = e.get("size")
        mb = f"{size / 1_000_000:.0f}" if isinstance(size, int) else "?"
        licence = str(e.get("license", ""))
        url = str(e.get("licenseUrl", ""))
        link = f'<a href="{url}">{licence}</a>' if url.startswith("https://") else licence
        lines = [
            f"<b>{e.get('name', '')}</b>",
            fmt("Size: {mb} MB", mb=mb),
            fmt("Source: {url}", url=str(e.get("source", ""))),
            fmt("Licence: {licence}", licence=link),
            tr("You are responsible for the model's terms of use."),
        ]
        self.info.setText("<br>".join(lines))
        label = self.action_label()
        if e.get("available") is False:
            label = None
            self.status.setText(tr("This build cannot run this model."))
        elif label is None:
            self.status.setText(tr("The model is ready to use."))
        self.action.setText(label or "")
        self.action.setVisible(label is not None)
        self.action.setEnabled(self._job is None)

    def action_label(self) -> str | None:
        """The one missing step, or None when the model may run."""
        e = self.entry
        installed, accepted = e.get("installed") is True, e.get("accepted") is True
        if not installed:
            return tr("Download") if accepted else tr("Accept and download")
        if not accepted:
            return tr("Accept the licence and allow it to run")
        if e.get("approved") is not True:
            return tr("Allow it to run")
        return None

    def run_action(self) -> None:
        if not self.entry:
            return
        self.action.setEnabled(False)
        if self.entry.get("accepted") is True:
            self._after_accept()
        else:
            self._human("models.license.accept", {"record": self.entry.get("record")}, self._after_accept)

    def _after_accept(self) -> None:
        if self.entry.get("installed") is not True:
            self._download()
        else:
            params = {"record": self.entry.get("record"), "module": self.module}
            self._human("models.run.approve", params, self.refresh)

    def _human(self, command: str, params: dict[str, Any], then: Callable[[], None]) -> None:
        self.engine.execute_human(command, params, on_reply=lambda _r, _b: then(), on_error=self._failed)

    def _download(self) -> None:
        download = self.entry.get("download") or {}
        self.status.setText(tr("Downloading the model…"))

        def started(reply: Any, _b: bytes | None) -> None:
            job = reply.get("job") if isinstance(reply, dict) else None
            if isinstance(job, int):
                self._job = job
                self.close_button.setText(tr("Cancel"))  # closing the window cancels the download
                self._poll.start()
            else:
                self.status.setText("")
                self.refresh()

        self.engine.execute(str(download.get("command")), download.get("params") or {}, on_reply=started, on_error=self._failed)

    def _poll_job(self) -> None:
        def got(reply: Any, _b: bytes | None) -> None:
            if self._job is None:
                return
            jobs = reply if isinstance(reply, list) else []
            job = next((j for j in jobs if isinstance(j, dict) and j.get("id") == self._job), None)
            if job is not None and not job.get("finished"):
                done, total = job.get("done"), job.get("total")
                if isinstance(done, int) and isinstance(total, int) and total > 0:
                    self.status.setText(fmt("Downloading the model… {percent}%", percent=done * 100 // total))
                return
            self._end_job()
            result = (job or {}).get("result")
            error = result.get("error") if isinstance(result, dict) else None
            self.status.setText(str(error) if error else "")
            self.refresh()

        self.engine.execute("jobs.list", {}, on_reply=got, on_error=self._failed)

    def _end_job(self) -> None:
        self._poll.stop()
        self._job = None
        self.close_button.setText(tr("Close"))

    def done(self, result: int) -> None:
        if self._job is not None:
            self.engine.execute("jobs.cancel", {"job": self._job}, on_error=lambda _m: None)
            self._end_job()
        super().done(result)

    def _failed(self, message: str) -> None:
        self._end_job()
        self.status.setText(message)
        self.action.setEnabled(True)
