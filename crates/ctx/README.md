# cfa4-ctx

Context Mode core (layer L2), pure logic: no database, no I/O, no `unsafe`. Plan:
[`CFA4-APP-CONTEXT-MODE-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-APP-CONTEXT-MODE-001.md) C1,
[ADR 0017](../../docs/adr/ADR-0017-context-budget.md).

- `Budget`: a byte limit (256 B to 16 MiB) for one tool output.
- `classify` and `apply`: an output within the budget is `Outcome::Pass`; above it, `Outcome::Digest`
  with a `ctx://<id>` handle (first 8 bytes of the SHA-256, so equal outputs share one handle) and a
  preview: the most detailed skeleton of a JSON value that fits (every key of the top levels, counts of what was left out), or head, tail and every error, panic, failure and exit-code line of a log. An error output always keeps its
  head and tail, and a digest is never empty: even when the store cannot keep the text it says so.
- `MemoryCtxStore`: bounded by bytes and by entry count, least recently used out; `get` pages
  by byte offset on character boundaries (at most 1 MiB per page).
- Work log contract (C2-2): `LogEntry` (text redacted and bounded in `LogEntry::new`, so a failing
  redactor means nothing is stored), the typed `Query`, the `CtxBackend` trait and the
  in-memory fallback `MemoryCtxLog` (bounded; a full log drops and counts). The PostgreSQL backend
  is `cfa4-store`'s and must pass the same behaviour as `MemoryCtxLog`.

The MCP server (`cfa4-automation`) turns it on with `cfa4-cli mcp --budget BYTES`; durable storage
and search are the plan's C2. Hostile input (huge, deep or wide JSON, multibyte text, bad handles)
is an error or a bounded digest, covered by tests.
