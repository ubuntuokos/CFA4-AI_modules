"""Licence inventory of the SkillSpector scanner runtime (SKILLEVALUATOR-001, PK-3; plan 15.7).

The runtime is installed on request (``install-scanner``) and is not part of any package, so the package ships
what it must: SkillSpector's licence and third-party notices, and this inventory (name, version, licence of every
hash-locked dependency). ``generate`` reads an installed venv; ``check`` is the offline gate that the shipped inventory
still matches the lock files and holds no licence that is incompatible with GPL-3.0-or-later (R3.3).

    python -m cfa4_devtools.skillspector_licences generate <venv-python> -o dependencies.tsv
    python -m cfa4_devtools.skillspector_licences check
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_DIR = ROOT / "docs" / "development" / "skillevaluator"
DEFAULT_INVENTORY = ROOT / "docs" / "third-party" / "skillspector" / "dependencies.tsv"
HEADER = "name\tversion\tlicence"

# Not allowed in the scanner runtime: GPL-2.0-only, AGPL, unknown/proprietary (R3.2, R3.3).
FORBIDDEN = ("AGPL", "GPL-2.0-only", "GPL-2.0 ", "SSPL", "Proprietary", "UNKNOWN", "Commercial")
# A dist that declares no machine-readable licence; checked against its shipped licence file by hand.
MANUAL = {"tiktoken": "MIT"}

_PIN = re.compile(r"^\s*([A-Za-z0-9_.\-]+)==([^\s;\\]+)([^\n\\]*)", re.MULTILINE)
# Pins that apply only to another platform are not installed on Linux x86_64 (R5.1), so they are not inventoried.
_OTHER_PLATFORM = re.compile(r"(sys_platform|platform_system)\s*==\s*'(emscripten|win32|cygwin|darwin|Windows|Darwin)'")


def norm(name: str) -> str:
    return re.sub(r"[-_.]+", "-", name).lower()


def locked(directory: Path = DEFAULT_DIR) -> dict[str, str]:
    """Name and version of every package in the dependency lock and the build lock."""
    pins: dict[str, str] = {}
    for lock in sorted(directory.glob("skillspector-*.lock")):
        for name, version, marker in _PIN.findall(lock.read_text(encoding="utf-8")):
            if not _OTHER_PLATFORM.search(marker):
                pins[norm(name)] = version
    return pins


_PROBE = r"""
import importlib.metadata as m, re, sys
def norm(n): return re.sub(r"[-_.]+", "-", n).lower()
want = set(sys.argv[1:])
for d in sorted(m.distributions(), key=lambda d: norm(d.metadata["Name"])):
    name = norm(d.metadata["Name"])
    if name not in want:
        continue
    md = d.metadata
    lic = md.get("License-Expression") or ""
    if not lic:
        lic = " / ".join(c.split("::")[-1].strip() for c in md.get_all("Classifier") or [] if c.startswith("License ::"))
    if not lic:
        raw = (md.get("License") or "").strip()
        lic = raw if 0 < len(raw) < 60 and "\n" not in raw else ""
    print(name, d.version, lic, sep="\t")
"""


def generate(python: Path, directory: Path = DEFAULT_DIR) -> str:
    """The inventory text, from the installed environment of ``python`` (the scanner's venv)."""
    pins = locked(directory)
    names = sorted({*pins, "skillspector"})
    out = subprocess.run([str(python), "-I", "-c", _PROBE, *names], capture_output=True, text=True, check=True).stdout
    rows = []
    for line in out.splitlines():
        name, version, lic = line.split("\t")
        rows.append((name, version, lic or MANUAL.get(name, "")))
    return "\n".join([HEADER, *("\t".join(r) for r in rows)]) + "\n"


def parse(text: str) -> list[tuple[str, str, str]]:
    lines = text.splitlines()
    if not lines or lines[0] != HEADER:
        raise ValueError("the inventory header is wrong")
    rows = []
    for line in lines[1:]:
        parts = line.split("\t")
        if len(parts) != 3:
            raise ValueError(f"not three columns: {line!r}")
        rows.append((parts[0], parts[1], parts[2]))
    return rows


def check(inventory: Path = DEFAULT_INVENTORY, directory: Path = DEFAULT_DIR) -> list[str]:
    """Problems found (empty when the inventory matches the locks and every licence is allowed)."""
    problems: list[str] = []
    try:
        rows = parse(inventory.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        return [f"cannot read the inventory: {exc}"]
    listed = {name: version for name, version, _ in rows}
    pins = locked(directory)
    for name, version in pins.items():
        if name not in listed:
            problems.append(f"{name} {version} is locked but not in the inventory")
        elif listed[name] != version:
            problems.append(f"{name}: lock says {version}, inventory says {listed[name]}")
    if "skillspector" not in listed:
        problems.append("skillspector itself is not in the inventory")
    for name, version, lic in rows:
        if not lic:
            problems.append(f"{name} {version} has no licence")
        elif any(bad in lic for bad in FORBIDDEN):
            problems.append(f"{name} {version}: licence {lic!r} is not allowed")
    return problems


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="verb", required=True)
    gen = sub.add_parser("generate")
    gen.add_argument("python", type=Path, help="python of the installed scanner venv")
    gen.add_argument("-o", "--output", type=Path)
    sub.add_parser("check")
    args = parser.parse_args(argv)
    if args.verb == "generate":
        text = generate(args.python)
        if args.output:
            args.output.write_text(text, encoding="utf-8")
        else:
            sys.stdout.write(text)
        return 0
    problems = check()
    for p in problems:
        print(f"error: {p}", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
