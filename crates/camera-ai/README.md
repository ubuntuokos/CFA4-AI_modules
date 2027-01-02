# cfa4-camera-ai

Layer L2. Phase F8 of [`CFA4-CAMERA-INTELLIGENCE-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-editor/docs/plans/CFA4-CAMERA-INTELLIGENCE-001.md): Camera AI Intelligence on the existing [`cfa4-ai-jobs`](../ai-jobs/README.md) / [`cfa4-ai-runtime-api`](../ai-runtime-api/README.md) contract.

The crate classifies camera observations and **only suggests**. Every suggestion carries a preview, a rationale and `PENDING_REVIEW`. Approved records change only through a human-only approval. The crate never downloads a model, never talks to the network, and never writes approved data from the analysis path.

## Capabilities

| Id | What it suggests |
|---|---|
| `camera.motion` | static / moving, and pan, tilt, zoom, dolly or tracking shot |
| `camera.lens` | focal length, sensor, horizontal FOV, wide / normal / tele |
| `camera.virtual_match` | how a virtual camera should move to match a reference shot |
| `camera.scene` | horizon, framing, headroom, camera-to-scene fit |
| `camera.production` | shot size, coverage gaps, screen-direction continuity |

## Safety

- Analysis never overwrites an approved record (`CAMAI_APPROVED_LOCKED`).
- Approval and rejection need a [`HumanGesture`] token. The engine issues that token only on `Session::execute_human` (the Qt GUI user-gesture path). CLI, MCP, the control channel and `ai-jobs` tool calls refuse `cameraAi.approve` / `cameraAi.reject`.
- Classical deterministic geometry runs on the CPU only with AI disabled (`aiEnabled: false`). With AI enabled, a missing local model is `Unavailable` → block (`CAMAI_UNAVAILABLE`); a missing GPU is `AIJOB_CPU_PROHIBITED`. There is no silent CPU fallback.
- An unknown or unclear model licence asks for a warning and one-time acceptance (`NeedsAcceptance`). It is not a prohibition. A known, acceptable licence needs no extra acceptance.
- Optional model output is accepted only when the caller already has a ready local model and an eligible GPU. This crate never fetches weights (`source_uri` is ignored, same rule as `ai-runtime-api`).
- Language-dependent narrative is **not** used: labels are stable ids. UI strings live in `i18n/<lang>.tsv`. The 35 CFA4 language codes are accepted; an unknown language is refused (no silent fallback), matching [`https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-AI-NYELVI-LEFEDETTSEG-TERV-2026-12-12.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-AI-NYELVI-LEFEDETTSEG-TERV-2026-12-12.md).

F1–F3 (`camera-core`, tracking, reconstruction) live in the editor repository. This crate consumes their observation JSON; it does not own Camera Entity storage.

Suggestions stay in the session store (`Session.camera_ai`) and are not written into the project file. Every suggestion and decision is also recorded on the central `cfa4-approval` ledger (`Session.approvals`, camera plan 15.2): analysis submits a version for review, and only a person's `cameraAi.approve` / `cameraAi.reject` decides it. The ledger crate is the editor's, vendored byte-for-byte into `vendor/cfa4-editor/cfa4-approval`; this crate does not depend on it (the engine binds it). Like the store, the ledger lives as long as the session.

Test: `cargo test -p cfa4-camera-ai`.
