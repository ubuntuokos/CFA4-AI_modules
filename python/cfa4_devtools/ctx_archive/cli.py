# SPDX-License-Identifier: GPL-3.0-or-later
"""Command line: ``python -m cfa4_devtools.ctx_archive <index|search|fetch|stats|purge> --project P ...``.

Errors are reported as one line and exit code 2; the tool never raises into the caller. Index input comes from
stdin or ``--file``. Nothing here runs commands or touches the network.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from . import handoff, policy
from .store import MAX_INPUT_BYTES, Archive, ArchiveError, render


def _parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="ctx_archive", description=__doc__)
    p.add_argument("--project", required=True)
    p.add_argument("--dir", type=Path, default=None, help="archive directory (default: ~/.cache/cfa4-ctx-archive)")
    p.add_argument("--policy", type=Path, default=None, help="policy file (default: config/dev/ctx-archive.toml)")
    sub = p.add_subparsers(dest="cmd", required=True)
    i = sub.add_parser("index")
    for name in ("task", "session", "agent", "tool", "label"):
        i.add_argument(f"--{name}", required=True)
    i.add_argument("--kind", choices=["evidence", "work"], default=None)
    i.add_argument("--file", type=Path, default=None, help="read this file instead of stdin")
    s = sub.add_parser("search")
    s.add_argument("query", nargs="+")
    s.add_argument("--task")
    s.add_argument("--session")
    s.add_argument("--tool")
    s.add_argument("--kind", choices=["evidence", "work"])
    s.add_argument("--limit", type=int, default=5)
    f = sub.add_parser("fetch")
    f.add_argument("source", type=int)
    f.add_argument("seq", type=int)
    sub.add_parser("stats")
    sub.add_parser("prune", help="delete everything older than the policy retention")
    h = sub.add_parser("handoff", help="T2 handoff block: 'render' (JSON on stdin) or 'check' (PR text on stdin)")
    h.add_argument("action", choices=["render", "check"])
    g = sub.add_parser("purge")
    g.add_argument("--session")
    g.add_argument("--source", type=int)
    g.add_argument("--older-than-days", type=float)
    g.add_argument("--all", action="store_true")
    return p


def _read(path: Path | None) -> bytes:
    stream_limit = MAX_INPUT_BYTES + 1
    if path is not None:
        with path.open("rb") as fh:
            return fh.read(stream_limit)
    return sys.stdin.buffer.read(stream_limit)


def main(argv: list[str] | None = None) -> int:
    args = _parser().parse_args(argv)
    try:
        if args.cmd == "handoff":
            return _handoff(args.action)
        pol = policy.load(args.policy) if args.cmd in ("purge", "prune") else policy.require_enabled(args.policy)
        archive = Archive(args.project, args.dir)
        try:
            if args.cmd == "index":
                result = archive.index(_read(args.file), task=args.task, session=args.session, agent=args.agent,
                                       tool=args.tool, label=args.label, kind=args.kind)
                print(json.dumps(result, ensure_ascii=False))
            elif args.cmd == "search":
                print(render(archive.search(args.query, task=args.task, session=args.session, tool=args.tool,
                                            kind=args.kind, limit=args.limit)))
            elif args.cmd == "fetch":
                print(render_one(archive.fetch(args.source, args.seq)))
            elif args.cmd == "stats":
                print(json.dumps(archive.stats()))
            elif args.cmd == "prune":
                print(json.dumps({"purged": archive.purge(older_than_days=pol.retention_days)}))
            else:
                print(json.dumps({"purged": archive.purge(session=args.session, source=args.source,
                                                          older_than_days=args.older_than_days, everything=args.all)}))
        finally:
            archive.close()
    except (ArchiveError, policy.PolicyError, handoff.HandoffError, OSError) as exc:
        print(f"ctx_archive: {exc}", file=sys.stderr)
        return 2
    return 0


def render_one(text: str) -> str:
    from .store import UNTRUSTED_CLOSE, UNTRUSTED_OPEN
    return UNTRUSTED_OPEN + text + UNTRUSTED_CLOSE


def _handoff(action: str) -> int:
    raw = sys.stdin.buffer.read(65537).decode("utf-8", errors="replace")
    if action == "render":
        try:
            data = json.loads(raw)
            if not isinstance(data, dict):
                raise TypeError("JSON object required")
            print(handoff.render(handoff.Handoff(**data)))
        except (TypeError, ValueError) as exc:  # includes JSONDecodeError and HandoffError
            raise handoff.HandoffError(str(exc)) from exc
        return 0
    block = handoff.extract(raw)
    problems = handoff.check(block) if block is not None else ["no handoff block found"]
    if problems:
        print("ctx_archive: handoff invalid: " + "; ".join(problems), file=sys.stderr)
        return 2
    print("handoff ok")
    return 0
