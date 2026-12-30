# cfa4-ai-runner

AI-F2 WP4b (L5). Runs one AI job through its phases with every change written to the `ai` schema
first, and runs the model in a `cfa4-ai-workers` process.

- one claim per attempt (`pending` to `preparing_model`): two runners never start the worker twice;
- the licence flag reaches the worker only from `ai.license_acceptance`;
- worker crash, out of memory, timeout and cancel are recorded kinds;
- a database error is an error value; `Runner::recover` settles the jobs a vanished supervisor left
  in the middle (failed as `worker_crash`, a new attempt up to 3).

The gate tests (`tests/gate.rs`) need a PostgreSQL (`cfa4_store::testdb`) and use scripted workers.

`live_sink` (N3d, ORCHESTRATION-igazítás): `LiveAiJobSink`, the live `AiJobSink` of `cfa4-workforce-ai`. A `JobResolver` supplies what the spec does not carry (model and input hash, resources, worker command, project, input); a job it cannot describe, or whose profile contradicts the request's seed or class, is rejected. The sink writes the `ai.job` row, runs the job with the `Runner` (at most `max_active` at once, default 1; the rest is stored, queued in order and answered `WaitingAdmission`) and never runs a task the database already holds, except a `pending` one left by a restart. `submit` is synchronous and must be called from outside the runtime (inside it answers `Rejected`). `cancel` / `cancel_all` stop jobs; `with_observer` reports every finished run (for the provenance connector, N10).

`history` and `cache` (AI-JOBS-001 WP7): the database adapters of two `cfa4-ai-jobs` ports.
`PgRunHistory` appends a finished run to `tasks.run_history`. `PgResultCache` keeps each cached
result as a small entry file under a directory of the caller's choice, indexed in `cache.entry`
(one tier per instance; a row without a readable entry file is a miss and is dropped). The row's
size is the size of the entry file, not of the asset.
