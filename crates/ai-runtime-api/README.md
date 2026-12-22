# cfa4-ai-runtime-api

Layer L2. F1 of CFA4-MAGNITUDE-RUNTIME-ADOPTION-001 (plan FINAL 1.0, §3.3, §4–§7). Status: **In Progress** (contract and unit/contract tests only; no engine is connected, nothing here claims a working inference runtime).

The stable, engine-agnostic contract between CFA4's AI Job Manager / application services and any local inference engine. No upstream engine type appears in it. No network, no download, no `unsafe`.

- `types`: runtime, device, model manifest and status, request/response, stream events (plan §4.1–§4.4).
- `RuntimeError` and `retry_class()`: validation, integrity, licence, resource, security and adapter errors are never retried automatically; a crash restarts only by Job Manager policy (§4.6).
- `RuntimeState`, `ModelState`, `JobState` with checked `transition()` (§5–§7). Inference is allowed only on a `Resident` model.
- `InferenceRequest::validate` with `RequestLimits` and `PathAllowlist` (absolute, no `..`, symlinks resolved, inside an allowed root) for hostile numbers and file input (S4, S5).
- `validate_registration`, `check_ready_preconditions`: only an existing, user-installed local file; size, SHA-256 and an accepted licence precede `Ready` (AC-03). `source_uri` is never read.
- `collect_stream`: a stream without a single final event is a failure, never a success (§4.3).
- Traits `ModelRegistry`, `InferenceRuntime`, `RuntimeProviderFactory`. Only an adapter crate implements them.
- Feature `mock`: a scripted in-memory runtime; `tests/contract.rs` is the contract suite a Magnitude adapter must also pass.
- Audio-layer F1 (CFA4-AUDIO-LAYER-MASTER-PLAN-001): `InferenceTask::{AudioTts,AudioVad,AudioAlign,VoiceDesign,AudioSfxGen}`, `CapabilityDescriptor`, `BackendKind::Rocm`. Existing variants and JSON stay valid. No engine, no download.

## Where the plan is silent (narrowest reading, AGENTS.md R0.1)

- `Stopped` may be followed only by `Starting` (explicit enable) or `Disabled`.
- Model re-assessment (`Assessing`) may follow `LicensePending`, `ResourceInsufficient`, `Incompatible`, `MissingFiles`, `HashMismatch` and `Failed`.
- `InferenceResponse.device_requested` is an addition so a fallback is never silent (§10.2 rule 6).
- `InferenceChunk::Final` is the explicit terminal event (§4.3).

Test: `cargo test -p cfa4-ai-runtime-api --features mock`.
