# cfa4-runtime-supervisor

Layer L2. F2 of CFA4-MAGNITUDE-RUNTIME-ADOPTION-001 (plan D2, S3, S4, S6). Status: **In Progress**; verified only against a fake service (a shell script speaking the managed-launch protocol), **not yet against the real Magnitude binary**.

Starts the pinned inference service (`packaging/magnitude-version.env`, built by `scripts/dev/build-magnitude.sh`) as a private child process, following the upstream's managed-launch protocol: `serve --bind 127.0.0.1:PORT --instance-id ID --exit-on-stdin-eof --installation …`, the private token only in `MAGNITUDE_ICN_AUTH_TOKEN` (never in a command line or a log), a cleared environment, its own process group, the `MAGNITUDE_ICN_READY {json}` line on stdout and `{"type":"shutdown"}` on stdin.

- The ready record is checked: type, protocol 1, API version 2, origin equal to the loopback address we chose, instance id, and pid equal to our child. Anything else kills the child.
- Bounded stdout reads, startup and shutdown timeouts, kill after an ignored shutdown, shutdown on drop. No automatic restart.
- `SessionToken`: 256 random bits, `Debug`/`Display` redacted.
- No network, no download, no `unsafe`, no dependency on the runtime API crate (the adapter maps `SupervisorError`).

Not done here (stated so it is not assumed): blocking the child's outbound network (seccomp/namespace hardening, F7), the real-binary lifecycle test, the HTTP client (adapter).

Test: `cargo test -p cfa4-runtime-supervisor`.
