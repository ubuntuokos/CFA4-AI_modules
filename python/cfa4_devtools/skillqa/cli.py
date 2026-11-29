# SPDX-License-Identifier: GPL-3.0-or-later
"""``python -m cfa4_devtools.skillqa <verb> ... --json``: one JSON envelope on stdout, nothing else.

The entry point never raises: every failure is ``{"ok": false, "code": ..., "detail": ...}``. Exit
code 0 means the envelope is valid (``ok`` may be false); non-zero means the entry itself broke.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any

from . import registry
from .errors import SKILLQA_BAD_ARGUMENTS, SKILLQA_INTERNAL, SkillQaError
from .intake import read_skill

ENVELOPE_SCHEMA = "cfa4.skillqa.result/1"


def _envelope(ok: bool, data: dict[str, Any] | None = None, code: str | None = None, detail: str | None = None) -> dict[str, Any]:
    return {"schema": ENVELOPE_SCHEMA, "ok": ok, "code": code, "detail": detail, "data": data or {}}


class _Parser(argparse.ArgumentParser):
    def error(self, message: str) -> Any:  # argparse would print to stderr and exit(2)
        raise SkillQaError(SKILLQA_BAD_ARGUMENTS, message)


def _build_parser() -> _Parser:
    parser = _Parser(prog="cfa4_devtools.skillqa", add_help=False)
    verbs = parser.add_subparsers(dest="verb", required=True, parser_class=_Parser)
    imp = verbs.add_parser("import", add_help=False)
    imp.add_argument("path")
    imp.add_argument("--origin", default=None)
    imp.add_argument("--registry", default=None)
    imp.add_argument("--json", action="store_true")
    lst = verbs.add_parser("list", add_help=False)
    lst.add_argument("--registry", default=None)
    lst.add_argument("--json", action="store_true")
    return parser


def run(argv: list[str]) -> dict[str, Any]:
    try:
        args = _build_parser().parse_args(argv)
        root = Path(args.registry) if args.registry else registry.default_root()
        if args.verb == "import":
            source = read_skill(args.path)
            directory, existing = registry.import_skill(source, root, args.origin)
            return _envelope(
                True,
                {
                    "input_sha256": source.input_sha256,
                    "already_imported": existing,
                    "name": source.frontmatter.get("name"),
                    "files": len(source.files),
                    "total_bytes": source.total_bytes,
                    "intake_notes": source.notes,
                    "state": "imported",
                    "registry_path": str(directory),
                },
            )
        return _envelope(True, {"skills": registry.list_skills(root)})
    except SkillQaError as exc:
        return _envelope(False, code=exc.code, detail=exc.detail)
    except Exception as exc:  # last resort: a bug here is an error envelope, never a traceback
        return _envelope(False, code=SKILLQA_INTERNAL, detail=type(exc).__name__)


def main(argv: list[str] | None = None) -> int:
    envelope = run(sys.argv[1:] if argv is None else argv)
    sys.stdout.write(json.dumps(envelope, sort_keys=True, ensure_ascii=True) + "\n")
    return 0
