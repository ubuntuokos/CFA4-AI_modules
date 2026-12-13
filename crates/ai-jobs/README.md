# cfa4-ai-jobs

Layer L2. AI-F2, work package WP1 (plan: `/cfa4-ai/CFA4-AI-F2-MUNKACSOMAGOK-2026-12-13.md`; ADR-0008 F2, S3). Status: **In Progress** (WP1 of 5: pure job model, tested; no storage, no worker, no process yet).

- `JobSpec`: capability, implementation, **class** (`Preview` / `Background` / `Final`, S3), pinned `seed` and `params` in every class, model and input SHA-256, resource needs. `validate()` bounds every text and number; `cache_key()` is the SHA-256 over all of it **including the class**, so a preview result never shares a key with, and cannot overwrite, a final one. `new_task()` makes the `cfa4-tasks` task (not resumable; the model hash is the batch key).
- `AiPhase`: `pending → preparing_model → loading → running → finishing → succeeded`, with `failed` / `cancelled` from any non-terminal phase; terminal phases are final. `AiJob` keeps the bounded history.
- `FailureKind` and `retryable()`: only worker crash, timeout and database outage may be retried by the Job Manager, at most `MAX_ATTEMPTS`; integrity, licence, security, invalid input and OOM never repeat on their own.

Not done here (later WPs): persistence of phases in `ai.job` (needs an `ai` migration), the worker protocol and supervisor (`cfa4-ai-workers`, WP2), the ONNX worker (WP3), the gate tests (WP4).

Test: `cargo test -p cfa4-ai-jobs`.
