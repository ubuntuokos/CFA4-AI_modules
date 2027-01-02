# cfa4-amperite-adapter

Transport to the optional Amperite service (`basalt serve`, NVIDIA `sm_86` only), which the user
builds locally (CFA4-AMPERITE-INTEGRATION-001, D15). CFA4 ships no Amperite binary.

- The service runs under `cfa4-runtime-supervisor`: cleared environment, own process group,
  allowlisted version, `127.0.0.1` only, an API key in a `0600` file (never on the command line).
- Ready means: the `[server] ready` line from our own child, then `loaded` and not `loading`
  from `GET /health` (it answers `200` while the model still loads).
- Start and requests are bounded by a timeout and can be cancelled.
- Stop is SIGTERM, a bounded wait (default 60 s), then kill.

`AmperiteRuntime` implements the runtime traits (SZ4c): `load_model` starts the service for a\nregistered `.basalt` file and `unload_model` stops it; text and chat only, thinking off\n(`reasoning_effort: none`); cancelling closes the connection, which stops the generation.\n\nNot here yet: the `sm_86` device gate and provider registration (SZ4d). Tested against a fake\nservice that follows what the real one did on the reference machine.\n