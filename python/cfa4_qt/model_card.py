"""The data sheet of an installed model with its searchable tensor list
(CFA4-MODEL-MANAGER-001 15.3/J, AC-54). Read only: everything shown comes from ``models.installed``
(with ``key``) and ``models.tensors``; the texts of a model file are shown as plain text."""

from __future__ import annotations

from typing import Any

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QDialog, QHBoxLayout, QLabel, QLineEdit, QListWidget, QPushButton, QVBoxLayout, QWidget

from .i18n import N_, decimal, fmt, tr

# what an engine sends is untrusted
MAX_LINES = 500

VERDICTS = {
    "clean": N_("No known problem found"),
    "suspicious": N_("Suspicious"),
    "incomplete": N_("Incomplete"),
    "error": N_("Damaged or unreadable"),
    "malicious": N_("Malicious"),
}
SEVERITIES = {"low": N_("Low"), "medium": N_("Medium"), "high": N_("High"), "critical": N_("Critical")}


def _dicts(value: Any) -> list[dict[str, Any]]:
    return [v for v in value if isinstance(v, dict)][:MAX_LINES] if isinstance(value, list) else []


def _count(value: Any) -> str:
    return f"{value:,}".replace(",", "\u00a0") if isinstance(value, int) else tr("unknown")


def card_text(model: dict[str, Any]) -> str:
    """The data sheet of one ``models.installed`` row with ``details``, as plain text."""
    d = model.get("details")
    d = d if isinstance(d, dict) else {}
    verdict = VERDICTS.get(str(d.get("verdict")))
    dtypes = d.get("dtypes")
    types = ", ".join(f"{k}: {_count(v)}" for k, v in dtypes.items()) if isinstance(dtypes, dict) else ""
    lines = [
        f"{tr('Source URL:')} {d.get('sourceUrl') or tr('unknown')}",
        f"{tr('Revision:')} {model.get('revision') or tr('unknown')}",
        fmt("Verdict: {verdict}", verdict=tr(verdict) if verdict else tr("Not checked")),
        fmt("Tensors: {count}", count=_count(d.get("tensorCount"))),
        fmt("Parameters: {count}", count=_count(d.get("parameterCount"))),
        fmt("Data types: {types}", types=types or tr("unknown")),
    ]
    for x in _dicts(d.get("findings")):
        severity = SEVERITIES.get(str(x.get("severity")))
        level = tr(severity) if severity else tr("unknown")
        lines.append(f"{x.get('file', '?')} ({level}): {x.get('description', '')}")
    files = _dicts(d.get("files"))
    lines.append(fmt("Files: {count}", count=len(files)))
    for f in files:
        size = decimal(f"{int(f.get('sizeBytes') or 0) / 1024**3:.2f}")
        lines.append(f"  {f.get('fileName', '')}  {size} GB  SHA-256 {f.get('sha256', '')}")
    return "\n".join(lines)


def tensor_lines(reply: Any) -> list[str]:
    r = reply if isinstance(reply, dict) else {}
    return [
        f"{t.get('name', '')}  {t.get('dtype', '')}  {t.get('shape', [])}  ({t.get('file', '')})"
        for t in _dicts(r.get("tensors"))
    ]


class ModelCardDialog(QDialog):
    def __init__(self, engine: Any, key: str, parent: QWidget | None = None) -> None:
        super().__init__(parent)
        self.engine = engine
        self.key = key
        self.setObjectName("dialog.modelCard")
        self.setWindowTitle(fmt("Data sheet: {model}", model=key))
        self.resize(640, 560)
        root = QVBoxLayout(self)
        self.info = QLabel("")
        self.info.setObjectName("modelCard.info")
        self.info.setTextFormat(Qt.TextFormat.PlainText)
        self.info.setWordWrap(True)
        self.info.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse)
        root.addWidget(self.info)
        row = QHBoxLayout()
        self.search = QLineEdit()
        self.search.setObjectName("modelCard.search")
        self.search.setPlaceholderText(tr("Search tensors…"))
        self.search.returnPressed.connect(self.run_tensors)
        self.show_tensors = QPushButton(tr("Show tensors"))
        self.show_tensors.setObjectName("modelCard.tensors")
        self.show_tensors.clicked.connect(self.run_tensors)
        row.addWidget(self.search, 1)
        row.addWidget(self.show_tensors)
        root.addLayout(row)
        self.tensors = QListWidget()
        self.tensors.setObjectName("modelCard.list")
        root.addWidget(self.tensors, 1)
        self.note = QLabel("")
        self.note.setObjectName("modelCard.note")
        self.note.setTextFormat(Qt.TextFormat.PlainText)
        self.note.setWordWrap(True)
        root.addWidget(self.note)
        close = QPushButton(tr("Close"))
        close.setObjectName("modelCard.close")
        close.setAutoDefault(False)
        close.clicked.connect(self.close)
        root.addWidget(close)
        self.engine.execute("models.installed", {"key": key}, on_reply=self._got_card, on_error=self.info.setText)

    def _got_card(self, reply: Any, _blob: bytes | None) -> None:
        models = _dicts(reply.get("models") if isinstance(reply, dict) else None)
        self.info.setText(card_text(models[0]) if models else tr("unknown"))

    def run_tensors(self) -> None:
        params = {"key": self.key, "search": self.search.text().strip()}
        self.engine.execute("models.tensors", params, on_reply=self._got_tensors, on_error=self._no_tensors)

    def _no_tensors(self, message: str) -> None:
        self.tensors.clear()
        self.note.setText(message)

    def _got_tensors(self, reply: Any, _blob: bytes | None) -> None:
        r = reply if isinstance(reply, dict) else {}
        self.tensors.clear()
        self.tensors.addItems(tensor_lines(r))
        lines = [
            fmt("{shown} of {count} tensors shown", shown=self.tensors.count(), count=_count(r.get("matched"))),
        ]
        unread = r.get("unread")
        if isinstance(unread, list) and unread:
            lines.append(fmt("Not readable: {names}", names=", ".join(str(n) for n in unread[:20])))
        self.note.setText("\n".join(lines))
