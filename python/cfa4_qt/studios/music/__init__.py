# SPDX-License-Identifier: GPL-3.0-or-later
"""Music Studio (CFA4-CREATIVE-AI-WORKFLOW-001 29.4, phase F): standalone ``.cfamusic`` projects
with versions, lyrics and imported material. No video project, AI, model or network is needed."""

from __future__ import annotations

from typing import Any


def register(host: Any) -> None:
    """Called by the editor's studio host (ADR 0025)."""
    # the editor's modules are imported here, so that listing the package needs no Qt
    from ...i18n import tr
    from .panel import MusicPanel

    panel = MusicPanel(host)
    dock = host.add_panel("Music Studio", panel)

    def new_project() -> None:
        dock.show()
        dock.raise_()
        panel.new_project()

    host.add_menu_action("studio.music.new", tr("Music Project…"), new_project, new_project=True)
