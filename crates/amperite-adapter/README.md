# cfa4-amperite-adapter

Transport to the optional Amperite service (`basalt serve`, NVIDIA `sm_86` only), which the user
builds locally (CFA4-AMPERITE-INTEGRATION-001, D15). CFA4 ships no Amperite binary.

- The service runs under `cfa4-runtime-supervisor`: cleared environment, own process group,
  allowlisted version, `127.0.0.1` only, an API key in a `0600` file (never on the command line).
- Ready means: the `[server] ready` line from our own child, then `loaded` and not `loading`
  from `GET /health` (it answers `200` while the model still loads).
- Start and requests are bounded by a timeout and can be cancelled.
- Stop is SIGTERM, a bounded wait (default 60 s), then kill.

`AmperiteRuntime` implements the runtime traits (SZ4c): `load_model` starts the service for a
registered `.basalt` file and `unload_model` stops it; text and chat only, thinking off
(`reasoning_effort: none`); cancelling closes the connection, which stops the generation.

A failed load is `ModelIncompatible`, `ResourceRejected`, `ModelIntegrity` or `StartupFailed` from
the service's own words; an answer that holds only thinking text is an error. The registry checks
the pack (all parts and `pack_id`) with `cfa4_ai_models::basalt`. Nothing depends on a model name.

`AmperiteFactory` exists only with an available, not excluded NVIDIA `sm_86` card (one card, the
display card last). The service offers it with `--provider amperite --amperite <basalt>
--amperite-version <line>`, registers it as `validation_pending` (never chosen automatically) and
records `discovered` (L0) evidence per card; validation is SZ5. Tested against a fake
service that follows what the real one did on the reference machine.
