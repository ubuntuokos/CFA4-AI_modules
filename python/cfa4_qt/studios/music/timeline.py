# SPDX-License-Identifier: GPL-3.0-or-later
"""Puts an audio file on the video timeline through the engine's edit plans (ADR 0025): one plan
imports it, a second one places it (two undo steps, because a plan does not hand the imported
item's id to a later step)."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path
from typing import Any

from ...i18n import tr

# Called once: with "" on success, else with why nothing more was done.
Done = Callable[[str], None]


def _items(node: Any) -> set[int]:
    """The item ids of a ``project.inspect`` bin tree."""
    found: set[int] = set()
    for child in node.get("children", []):
        if "item" in child:
            found.add(child["item"])
        else:
            found |= _items(child)
    return found


def place_on_timeline(host: Any, audio: Path, done: Done) -> None:
    """Import ``audio`` and place it at the playhead on a new audio track of the open sequence."""

    def run(command: str, params: dict[str, Any], then: Callable[[Any], None]) -> None:
        def reply(result: Any, _data: Any = None) -> None:
            try:
                then(result)
            except (KeyError, TypeError, AttributeError) as error:  # an unexpected engine reply
                done(f"{command}: {type(error).__name__}: {error}")

        host.engine.execute(command, params, on_reply=reply, on_error=done)

    def plan(revision: int, step: str, params: dict[str, Any], then: Callable[[], None]) -> None:
        def prepared(result: Any) -> None:
            run("plan.commit", {"token": result["token"]}, lambda _committed: then())

        run("plan.prepare", {"plan": [{"id": step, "params": params}], "baseRevision": revision}, prepared)

    def look(before: Any) -> None:
        if before["activeSequence"] is None:
            done(tr("Open a sequence in the editor first."))
            return
        known = _items(before["root"])

        def imported(after: Any) -> None:
            new = sorted(_items(after["root"]) - known)
            if len(new) != 1:
                done(tr("The audio could not be imported."))
                return
            params = {"item": new[0], "audioTrack": "new", "video": False}
            plan(after["revision"], "timeline.place", params, lambda: done(""))

        plan(before["revision"], "file.import", {"paths": [str(audio)]}, lambda: run("project.inspect", {}, imported))

    run("project.inspect", {}, look)
