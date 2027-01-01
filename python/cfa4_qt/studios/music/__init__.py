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

    def from_track(_track: int) -> None:
        """MC-02: composing starts from an audio track. No video context is passed on; the result
        goes back with "Add to Video…". With a project already open, only the panel is shown."""
        dock.show()
        dock.raise_()
        if panel.path is None:
            panel.new_project()

    # editors before this menu existed keep the other entry point
    add = getattr(host, "add_audio_track_action", None)
    if add is not None:
        add("studio.music.fromTrack", tr("Music Project…"), from_track)
