# SPDX-License-Identifier: GPL-3.0-or-later
"""CFA4 developer context archive (CFA4-DEV-CONTEXT-MODE-001, CM5).

A small, offline, standard-library-only archive for large tool output of developer agents:
secret redaction before storage, SQLite FTS5 search (accent-insensitive words plus trigrams),
bounded replies and a purge/retention policy. Evidence (gate logs, CI results) is recorded but
never replaced by a summary. Original work under GPL-3.0-or-later; no third-party code.
"""
from __future__ import annotations

from .classify import EVIDENCE, WORK, classify
from .redact import redact
from .store import Archive, ArchiveError, Hit

__all__ = ["EVIDENCE", "WORK", "Archive", "ArchiveError", "Hit", "classify", "redact"]
