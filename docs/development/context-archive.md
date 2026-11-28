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
