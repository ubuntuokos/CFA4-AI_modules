# SPDX-License-Identifier: GPL-3.0-or-later
"""Story & Screenplay studio (CFA4-CREATIVE-AI-WORKFLOW-001 phase B): screenplays in Fountain,
FDX and CFA4 JSON, with branches and revisions. No AI, no model, no network."""

from __future__ import annotations

from typing import Any


def register(host: Any) -> None:
    """Called by the editor's studio host (ADR 0025)."""
    # the editor's modules are imported here, so that listing the package needs no Qt
    from ...i18n import tr
    from .panel import ScreenplayPanel

    panel = ScreenplayPanel(host)
    dock = host.add_panel("Screenplay", panel)

    def new_screenplay() -> None:
        dock.show()
        dock.raise_()
        panel.new_screenplay()

    host.add_menu_action("studio.screenplay.new", tr("Screenplay…"), new_screenplay, new_project=True)
    dock.visibilityChanged.connect(panel.shown)
