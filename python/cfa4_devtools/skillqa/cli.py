# SPDX-License-Identifier: GPL-3.0-or-later
"""``python -m cfa4_devtools.skillqa <verb> ... --json``: one JSON envelope on stdout, nothing else.

The entry point never raises: every failure is ``{"ok": false, "code": ..., "detail": ...}``. Exit
code 0 means the envelope is valid (``ok`` may be false); non-zero means the entry itself broke.
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import sys
from pathlib import Path
from typing import Any

from . import audit, draft, harness_install, lifecycle, registry, report
from .errors import SKILLQA_BAD_ARGUMENTS, SKILLQA_INTERNAL, SkillQaError
from .gate import Policy, acknowledgeable, load_policy
from .intake import read_skill
from .scan import run_scan
from .harness import HARNESSES
from .validate import DEFAULT_HARNESS, MODES, diff_findings, validate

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
    drf = verbs.add_parser("draft", add_help=False)
    drf.add_argument("--from", dest="sources", action="append", default=[])
    drf.add_argument("--draft", default=None)
    drf.add_argument("--registry", default=None)
    drf.add_argument("--json", action="store_true")
    dfs = verbs.add_parser("drafts", add_help=False)
    dfs.add_argument("--registry", default=None)
    dfs.add_argument("--json", action="store_true")
    val = verbs.add_parser("validate", add_help=False)
    val.add_argument("target")
    val.add_argument("--mode", choices=MODES, default="full")
    val.add_argument("--harness", choices=HARNESSES, default=DEFAULT_HARNESS)
    val.add_argument("--origin", default=None)
    val.add_argument("--registry", default=None)
    val.add_argument("--json", action="store_true")
    scn = verbs.add_parser("scan", add_help=False)
    scn.add_argument("target")
    scn.add_argument("--origin", default=None)
    scn.add_argument("--registry", default=None)
    scn.add_argument("--record", action="store_true")
    scn.add_argument("--json", action="store_true")
    rev = verbs.add_parser("review", add_help=False)
    rev.add_argument("target")
    rev.add_argument("--reviewer", default=None)
    rev.add_argument("--verdict", required=True)
    rev.add_argument("--note", required=True)
    rev.add_argument("--actor", choices=lifecycle.ACTORS, default="os_user")
    rev.add_argument("--acknowledge", action="append", default=[])
    rev.add_argument("--policy", default=None)
    rev.add_argument("--registry", default=None)
    rev.add_argument("--json", action="store_true")
    for name in ("gate", "activate", "deactivate", "quarantine", "release", "delete"):
        sub = verbs.add_parser(name, add_help=False)
        sub.add_argument("target")
        sub.add_argument("--actor", choices=lifecycle.ACTORS, default="os_user")
        sub.add_argument("--registry", default=None)
        sub.add_argument("--policy", default=None)
        sub.add_argument("--confirm", action="store_true")
        sub.add_argument("--override-reason", default=None)
        sub.add_argument("--reason", default=None)
        sub.add_argument("--json", action="store_true")
    for name in ("harness-install", "harness-uninstall"):
        hin = verbs.add_parser(name, add_help=False)
        hin.add_argument("target")
        hin.add_argument("--actor", choices=lifecycle.ACTORS, default="os_user")
        hin.add_argument("--registry", default=None)
        hin.add_argument("--harness", default="claude-code")
        hin.add_argument("--scope", default="user")
        hin.add_argument("--project-dir", default=None)
        hin.add_argument("--no-dry-run", action="store_true")
        hin.add_argument("--confirm", action="store_true")
        hin.add_argument("--overwrite", action="store_true")
        hin.add_argument("--json", action="store_true")
    fil = verbs.add_parser("files", add_help=False)
    fil.add_argument("target")
    fil.add_argument("--policy", default=None)
    fil.add_argument("--registry", default=None)
    fil.add_argument("--json", action="store_true")
    ins = verbs.add_parser("installs", add_help=False)
    ins.add_argument("target")
    ins.add_argument("--registry", default=None)
    ins.add_argument("--json", action="store_true")
    rep = verbs.add_parser("report", add_help=False)
    rep.add_argument("target")
    rep.add_argument("--format", choices=("json", "md"), default="json")
    rep.add_argument("--policy", default=None)
    rep.add_argument("--registry", default=None)
    rep.add_argument("--json", action="store_true")
    lst = verbs.add_parser("list", add_help=False)
    lst.add_argument("--stale", action="store_true")
    lst.add_argument("--policy", default=None)
    lst.add_argument("--registry", default=None)
    lst.add_argument("--json", action="store_true")
    return parser


def _scan(args: argparse.Namespace, root: Path) -> dict[str, Any]:
    """Run the scanner on the registry copy (read only); nothing is written to the registry here."""
    if Path(args.target).is_dir():
        source = read_skill(args.target)
        directory, _ = registry.import_skill(source, root, args.origin)
    else:
        directory = registry.resolve_id(root, args.target)
        source = read_skill(directory / "source")
    if source.input_sha256 != directory.name:
        raise SkillQaError(SKILLQA_INTERNAL, "registry copy does not match its id")
    result = run_scan(directory / "source")
    if getattr(args, "record", False):
        registry.record_scan(directory, result.to_dict())
    return _envelope(True, {"input_sha256": source.input_sha256, "scan": result.to_dict(), "registry_path": str(directory)})


def _validate(args: argparse.Namespace, root: Path) -> dict[str, Any]:
    if args.mode == "security":
        return _scan(args, root)
    if Path(args.target).is_dir():  # a path is imported first (D1), then validated from the registry copy
        source = read_skill(args.target)
        directory, _ = registry.import_skill(source, root, args.origin)
        dir_name: str | None = Path(args.target).resolve().name
    else:
        directory = registry.resolve_id(root, args.target)
        source = read_skill(directory / "source")
        dir_name = None
    result = validate(source, args.mode, dir_name=dir_name, executable=registry.executable_paths(directory), harness=args.harness)
    if source.input_sha256 != directory.name:
        raise SkillQaError(SKILLQA_INTERNAL, "registry copy does not match its id")
    if args.mode == "revalidate":
        previous = registry.last_validation(directory)
        result["previous"] = None if previous is None else {
            "rules_version": previous.get("rules_version"),
            "at": previous.get("at"),
            "diff": diff_findings(previous.get("findings", []), result["findings"]),
        }
    if args.mode in ("full", "revalidate"):
        registry.record_validation(directory, result)
    return _envelope(True, {"validation": result, "registry_path": str(directory)})


def _lifecycle(args: argparse.Namespace, root: Path) -> dict[str, Any]:
    directory = registry.resolve_id(root, args.target)
    sink = audit.default_sink()  # fail closed: no audit log, no change
    policy = load_policy(Path(args.policy) if args.policy else None)
    verb = args.verb
    if verb == "gate":
        data = lifecycle.gate(directory, policy, sink, args.actor)
    elif verb == "activate":
        data = lifecycle.activate(directory, policy, sink, args.actor, args.confirm, args.override_reason)
    elif verb == "deactivate":
        data = lifecycle.deactivate(directory, sink, args.actor)
    elif verb == "quarantine":
        data = lifecycle.quarantine(directory, sink, args.actor, args.reason)
    elif verb == "delete":
        data = lifecycle.delete(root, directory, sink, args.actor, args.confirm, args.reason)
        return _envelope(True, {**data, "input_sha256": directory.name})
    else:
        data = lifecycle.release(directory, sink, args.actor)
    if verb in ("gate", "activate"):
        data.update(_fresh_report(directory, policy))
    return _envelope(True, {**data, "input_sha256": directory.name, "registry_path": str(directory)})


def _fresh_report(directory: Path, policy: Policy) -> dict[str, str]:
    """A report of the evidence this verdict or activation rests on. Without it an older report, made before the
    scan or the review, stays the newest one and ``skill.state`` refuses the skill. The verb has already happened,
    so a failure is named, not raised."""
    try:
        doc = report.build_report(directory, policy)
        report.store_report(directory, doc)
    except SkillQaError as exc:
        return {"report_error": exc.code}
    return {"report_id": str(doc["report_id"])}


def _harness(args: argparse.Namespace, root: Path) -> dict[str, Any]:
    directory = registry.resolve_id(root, args.target)
    sink = audit.default_sink()  # fail closed, a dry run is audited too
    common: dict[str, Any] = {
        "harness": args.harness,
        "scope": args.scope,
        "project_dir": args.project_dir,
        "dry_run": not args.no_dry_run,
        "confirm": args.confirm,
    }
    if args.verb == "harness-install":
        return _envelope(True, harness_install.install(directory, sink, args.actor, overwrite=args.overwrite, **common))
    return _envelope(True, harness_install.uninstall(directory, sink, args.actor, **common))


MAX_SHOWN_FILE = 40_000
MAX_SHOWN_TOTAL = 200_000


def _files(directory: Path) -> dict[str, Any]:
    """The skill's files as text, for the person's review. Bounded; a cut or a binary file is said, never hidden."""
    source = read_skill(directory / "source")
    if source.input_sha256 != directory.name:
        raise SkillQaError(SKILLQA_INTERNAL, "registry copy does not match its id")
    rows: list[dict[str, Any]] = []
    left = MAX_SHOWN_TOTAL
    for entry in source.files:
        data = source.contents[entry.path]
        try:
            text: str | None = data.decode("utf-8")
        except UnicodeDecodeError:
            text = None
        shown = None if text is None or "\0" in text else text[: min(MAX_SHOWN_FILE, left)]
        left -= len(shown or "")
        rows.append({"path": entry.path, "size": entry.size, "text": shown, "cut": shown is not None and len(shown) < len(text or "")})
    return {"files": rows}


def run(argv: list[str]) -> dict[str, Any]:
    try:
        args = _build_parser().parse_args(argv)
        root = Path(args.registry) if args.registry else registry.default_root()
        if args.verb == "import":
            made = draft.for_path(root, args.path)  # a draft of ours: record what it came from
            source = read_skill(args.path)
            if made is None:
                directory, existing = registry.import_skill(source, root, args.origin)
            else:
                directory, existing = registry.import_skill(source, root, args.origin or draft.ORIGIN_LABEL, draft.ORIGIN_KIND, made.derived_from)
                shutil.rmtree(made.directory, ignore_errors=True)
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
        if args.verb == "draft":
            chosen = draft.open_draft(root, args.draft) if args.draft else draft.create(root, args.sources)
            return _envelope(True, draft.describe(root, chosen))
        if args.verb == "drafts":
            return _envelope(True, {"drafts": draft.listing(root)})
        if args.verb == "scan":
            return _scan(args, root)
        if args.verb == "validate":
            return _validate(args, root)
        if args.verb in ("gate", "activate", "deactivate", "quarantine", "release", "delete"):
            return _lifecycle(args, root)
        if args.verb in ("harness-install", "harness-uninstall"):
            return _harness(args, root)
        if args.verb == "review":
            directory = registry.resolve_id(root, args.target)
            policy = load_policy(Path(args.policy) if args.policy else None)
            reviewer = args.reviewer if args.reviewer is not None else os.environ.get("USER") or "unknown"
            sink = audit.default_sink()  # fail closed: no audit log, no review
            entry = lifecycle.review(directory, policy, sink, args.actor, reviewer, args.verdict, args.note, args.acknowledge)
            return _envelope(True, {"review": entry, "registry_path": str(directory)})
        if args.verb == "files":
            directory = registry.resolve_id(root, args.target)
            policy = load_policy(Path(args.policy) if args.policy else None)
            doc = report.build_report(directory, policy)
            doc["acknowledgeable"] = acknowledgeable(policy, lifecycle.gather(directory))[:200]
            return _envelope(True, {**_files(directory), "report": doc})
        if args.verb == "installs":
            directory = registry.resolve_id(root, args.target)
            return _envelope(True, {"installs": harness_install.install_status(directory)})
        if args.verb == "report":
            directory = registry.resolve_id(root, args.target)
            doc = report.build_report(directory, load_policy(Path(args.policy) if args.policy else None))
            path = report.store_report(directory, doc)
            data: dict[str, Any] = {"report": doc, "report_path": str(path)}
            if args.format == "md":
                data["markdown"] = report.render_markdown(doc)
            return _envelope(True, data)
        skills = registry.list_skills(root)
        if args.stale:
            policy = load_policy(Path(args.policy) if args.policy else None)
            for row in skills:
                latest = report.latest_report(root / row["input_sha256"])
                row["stale_reasons"] = report.stale_reasons(latest, policy)
            skills = [row for row in skills if row["stale_reasons"]]
        return _envelope(True, {"skills": skills})
    except SkillQaError as exc:
        return _envelope(False, code=exc.code, detail=exc.detail)
    except Exception as exc:  # last resort: a bug here is an error envelope, never a traceback
        return _envelope(False, code=SKILLQA_INTERNAL, detail=type(exc).__name__)


def main(argv: list[str] | None = None) -> int:
    envelope = run(sys.argv[1:] if argv is None else argv)
    sys.stdout.write(json.dumps(envelope, sort_keys=True, ensure_ascii=True) + "\n")
    return 0
