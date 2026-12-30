# SPDX-License-Identifier: GPL-3.0-or-later
"""The part of the story graph the script itself says (ST-AC-07): who shares scenes with whom and
where. Built from the scene rows of ``cfa4-screenplay index``; nothing is stored."""

from __future__ import annotations

from collections import Counter
from typing import Any

from ...i18n import tr


def _line(label: str, counts: Counter[str]) -> str:
    """``label: ANNA (2), BEN``; most shared scenes first, then by name."""
    ordered = sorted(counts.items(), key=lambda item: (-item[1], item[0]))
    names = ", ".join(name if count == 1 else f"{name} ({count})" for name, count in ordered)
    return tr(label).replace("{list}", names)


def links(scenes: list[dict[str, Any]]) -> tuple[dict[str, list[str]], dict[str, list[str]]]:
    """Lines for every character and for every location, by name."""
    partners: dict[str, Counter[str]] = {}
    places: dict[str, Counter[str]] = {}
    visitors: dict[str, Counter[str]] = {}
    for scene in scenes:
        place = str(scene.get("location", ""))
        speakers = [str(name) for name in scene.get("characters") or []]
        for name in speakers:
            partners.setdefault(name, Counter()).update(other for other in speakers if other != name)
            if place:
                places.setdefault(name, Counter())[place] += 1
                visitors.setdefault(place, Counter())[name] += 1
    characters: dict[str, list[str]] = {}
    for name, others in partners.items():
        lines = [_line("Shares scenes with: {list}", others)] if others else []
        if name in places:
            lines.append(_line("Appears at: {list}", places[name]))
        characters[name] = lines
    locations = {place: [_line("Who is here: {list}", who)] for place, who in visitors.items()}
    return characters, locations
