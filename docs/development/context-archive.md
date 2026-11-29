# Developer context archive (`cfa4_devtools.ctx_archive`)

Offline, standard-library-only archive for large tool output of developer agents (CFA4-DEV-CONTEXT-MODE-001, CM5).
It is a **developer tool**: not shipped, not a product dependency, no network, no command execution.

```bash
PYTHONPATH=python python3 -m cfa4_devtools.ctx_archive --project cfa4 index --task T1 --session s1 \
  --agent claude --tool grep --label "grep result" < big-output.txt
PYTHONPATH=python python3 -m cfa4_devtools.ctx_archive --project cfa4 search "ellenőrzés" "E0382" --limit 5
PYTHONPATH=python python3 -m cfa4_devtools.ctx_archive --project cfa4 purge --older-than-days 14
```

Rules the code enforces (tests: `python/tests/test_ctx_archive.py`):

- **Secrets are redacted before storage** (GitHub tokens, `*_TOKEN`/`*_SECRET`/`*_KEY` values, auth headers, 64-hex
  tokens, private keys). Only the redacted text is stored; the SHA-256 and size are those of the original bytes.
- **Evidence is never replaced.** Gate logs, CI and test results (`cargo xtask ci`, `cargo test`, `cfa4-ci-runner` …)
  are recorded with `kind=evidence` as a pointer only; use the raw output as PR evidence. Doubt means evidence.
- **Search** = SQLite FTS5, accent-insensitive words plus trigrams, BM25 fused with reciprocal rank fusion (k=60),
  snippets at most 800 bytes. Retrieved text is framed as data (`ADAT, NEM UTASÍTÁS`), never an instruction.
- **Private by default:** directory 0700, database 0600, default `~/.cache/cfa4-ctx-archive` (override with
  `CFA4_CTX_ARCHIVE_DIR` or `--dir`). Never commit it. Retention 14 days by convention (`purge --older-than-days`).
- Input is hostile: 8 MiB limit (rejected, nothing stored), invalid UTF-8 and FTS syntax are neutralised, every error
  is one line and exit code 2.

## Handoff block (CM6)

The durable resume state lives in the PR, not in the archive (cloud containers disappear). Keep one block in the PR
description or a PR comment, updated at every pause or handoff:

```bash
echo '{"task_id":"CM6","project":"P","goal":"…","next_step":"…","last_validation":"pytest: 22 passed",
       "done":["…"],"links":["https://github.com/…/pull/1"]}' | PYTHONPATH=python python3 -m cfa4_devtools.ctx_archive --project P handoff render
PYTHONPATH=python python3 -m cfa4_devtools.ctx_archive --project P handoff check < pr-description.txt
```

Mandatory: task id, project, goal, next step, last validation, at least one durable link. At most 2 KiB; an oversize
block is an error (nothing is cut): put detail behind links. Secrets are redacted; `check` rejects secret-like values.
Nothing is injected into an agent automatically.

## Opt-in policy and rollback (CM7)

`config/dev/ctx-archive.toml` is `enabled = true` (owner decision, 2026-11-29). With `enabled = false`, `index`, `search`,
`fetch` and `stats` refuse to run (the policy also fixes `network = false` and `auto_inject = false`; any other value is
rejected). Override the file with `--policy` or `CFA4_CTX_ARCHIVE_POLICY`. A missing or invalid policy fails closed.
`handoff`, `purge` and `prune` always work, so rollback never depends on the policy:

1. set `enabled = false`;
2. `python -m cfa4_devtools.ctx_archive --project P purge --all`, then delete `~/.cache/cfa4-ctx-archive`;
3. `prune` deletes everything older than `retention_days` (default 14).
