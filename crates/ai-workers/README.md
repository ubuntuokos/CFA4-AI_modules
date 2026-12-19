# cfa4-ai-workers

Layer L3. AI-F2, work package WP2 (ADR-0008 F2). Status: **In Progress** (supervisor and protocol tested against scripted shell workers; no real model, no ONNX worker yet = WP3).

Starts a worker child process and runs jobs on it over **JSON lines** on stdin/stdout, protocol version 1:

- supervisor → worker: `run` (`jobId`, `seed`, `params`, `input`), `cancel`, `shutdown`;
- worker → supervisor: `ready` (`protocol`), `progress` (`permille` 0..=1000), `result` (`output`), `error` (`kind`, `message`), `cancelled`.

Rules kept: the worker announces `ready` within the start timeout; every line is at most 1 MiB, UTF-8 and strictly parsed (`deny_unknown_fields`), anything else kills the worker (`worker_crash`); a run has a deadline (`timeout`, kill); `cancel` gets a grace period, then a kill; `SIGKILL` we did not send is `out_of_memory`, any other signal or exit code is `worker_crash`; a worker-reported error keeps its `FailureKind` (integrity, licence, security are never retried, `cfa4-ai-jobs`); the child gets a cleared environment, no stderr and its own process group, and is killed on drop; the reader thread runs under `catch_unwind`.

Not here: sandboxing and network-egress enforcement (F7), the restart policy and the database record of attempts (WP4, `cfa4-ai-jobs`), the ONNX worker (WP3). Only the worker leader process is killed, not its descendants (an enforced sandbox is later work).

Test: `cargo test -p cfa4-ai-workers` (Linux, `/bin/sh`).
