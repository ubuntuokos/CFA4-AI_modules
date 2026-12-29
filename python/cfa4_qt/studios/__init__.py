# SPDX-License-Identifier: GPL-3.0-or-later
"""The creative studios of CFA4 AI modules (CFA4-CREATIVE-AI-WORKFLOW-001, editor ADR 0025).

Shipped as its own distribution, ``cfa4-studios`` (``pyproject.toml`` in this folder), into the
editor's ``cfa4_qt`` package. The editor calls each ``cfa4.studios`` entry point with its
``StudioHost``. This package is still empty: a studio adds its own subpackage and entry point line.
"""

from __future__ import annotations


def register(host: object) -> None:
    """Nothing to add yet."""
