# cfa4-runtime-supervisor

Layer L2. F2 of CFA4-MAGNITUDE-RUNTIME-ADOPTION-001 (plan D2, S3, S4, S6) and F3 of CFA4-AUDIO-LAYER-MASTER-PLAN-001: `audio` supervises `cfa4-audio-runtime-worker` (persistent child, U5 floor with default 12 GB VRAM / 16 GB RAM, adjustable through `CFA4_AI_VRAM_FLOOR_BYTES` / `CFA4_AI_RAM_FLOOR_BYTES`, cancel with SHM cleanup, crash isolation, explicit restart). `floor` is the single source of that threshold. Status: **In Progress**; verified against a fake service (8 tests) and, when `CFA4_MAGNITUDE_INSTALLATION` names an installation made by `scripts/dev/build-magnitude.sh`, against the **real pinned service** (`tests/real_binary.rs`: starts and reports ready, `/health` open, other routes 401 without or with a wrong token, 200 with ours, stops on the shutdown command). Verified once on 2026-12-11 on a CPU-only build; no model was loaded.

Starts the pinned inference service (`packaging/magnitude-version.env`, built by `scripts/dev/build-magnitude.sh`) as a private child process, following the upstream's managed-launch protocol: `serve --bind 127.0.0.1:PORT --instance-id ID --exit-on-stdin-eof --installation …`, the private token only in `MAGNITUDE_ICN_AUTH_TOKEN` (never in a command line or a log), a cleared environment, its own process group, the `MAGNITUDE_ICN_READY {json}` line on stdout and `{"type":"shutdown"}` on stdin.

- The ready record is checked: type, protocol 1, API version 2, origin equal to the loopback address we chose, instance id, and pid equal to our child. Anything else kills the child.
- Bounded stdout reads, startup and shutdown timeouts, kill after an ignored shutdown, shutdown on drop. No automatic restart.
- `SessionToken`: 256 random bits, `Debug`/`Display` redacted.
- No network, no download, no `unsafe`, no dependency on the runtime API crate (the adapter maps `SupervisorError`).

Not done here (stated so it is not assumed): blocking the child's outbound network (seccomp/namespace hardening, F7), any inference (no model), the HTTP client (adapter).

Test: `cargo test -p cfa4-runtime-supervisor`.

## Generic managed child (MR-04, NAI-4)

`process` holds the case every runtime provider child shares: `ChildSpec` (absolute binary, explicit environment, shutdown timeout) and `ManagedChild` (cleared environment, own process group, no inherited standard streams, bounded stop, stop on drop). The llama.cpp provider (`cfa4-llm-worker`, `provider` module) starts its worker through it; no automatic restart.

## Egress observation (plan F7, measured on the real service)

`tests/real_binary.rs` (run with `CFA4_MAGNITUDE_INSTALLATION`) lists the sockets the real service process holds, from `/proc/<pid>/fd` and the kernel's TCP/UDP tables, and fails on any that is not loopback. It passed on the pinned build. This is an **observation of one process at one moment**, not an enforcement: nothing here stops a later outbound connection (no network namespace or firewall is applied), so the network-egress rule stays a manual/observed property until an enforced sandbox exists. Skipped without an installation.

`scripts/dev/check-egress.sh -- COMMAND…` (tests: `tests/egress_check.rs`) runs a command in an empty user+network namespace under `strace -f` and fails (exit 1) if it or a child attempts a connect/send/bind towards a non-loopback address; exit 3 means the check cannot run here and is never a pass. It is an observation of one run, not an enforcement in the editor's launch path; the run against the real service is open in `docs/development/deferred-physical-tests.md`.
