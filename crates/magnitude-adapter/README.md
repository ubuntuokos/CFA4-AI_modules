# cfa4-magnitude-adapter

Layer L3. F2 of CFA4-MAGNITUDE-RUNTIME-ADOPTION-001. Status: **In Progress**.

Implements `cfa4-ai-runtime-api` (`RuntimeProviderFactory`, `InferenceRuntime`) over the pinned Magnitude service started by `cfa4-runtime-supervisor`. No upstream type leaves the crate; the service is reached only through the supervisor's loopback origin with the private token (own bounded HTTP/1.1 GET, loopback only).

**Verified (2026-12-11, CPU-only host, no model):** `probe` (identity, API version 2), `start` → `Ready`, `health`, `enumerate_devices` (maps the real `/api/v1/hardware` shape; CUDA and Vulkan reported unavailable on this host), `shutdown` → `Stopped` (`tests/real_service.rs`, needs `CFA4_MAGNITUDE_INSTALLATION`; skipped otherwise).

**Not implemented, and the adapter says so** (`RuntimeError::AdapterIncompatible`): model load/unload, `submit`, `submit_stream`, `cancel_job` (F3/F4). `supported_tasks` lists only text and chat generation, shown as Experimental until F4 verifies them.

Test: `cargo test -p cfa4-magnitude-adapter`; with the real service: `CFA4_MAGNITUDE_INSTALLATION=…/installation.json cargo test -p cfa4-magnitude-adapter --test real_service`.

## F4: inference (status: In Progress, not Verified)

`submit`, `submit_stream`, `cancel_job` map to `POST /v1/chat/completions` (text and chat only; files, structured output and other tasks are refused with `ModelIncompatible`). A stream always ends with exactly one `Final` chunk or one error; cancellation (the caller's token or `cancel_job`) and the deadline close the socket. `tests/fake_service.rs` proves this against a FAKE service. Nothing is verified against the real engine and a real model: that needs a local GGUF (Blocked), and `load_model`/`unload_model` stay `AdapterIncompatible` until then.

## F4: model admission gate (status: In Progress, not Verified)

`MagnitudeRuntime::with_registry(Arc<dyn ModelRegistry>)` turns the gate on. `load_model` admits a model only when the registry reports it `Ready`/`Resident` (files and hash re-checked there, licence accepted, resources assessed) and fewer than `max_resident_models` are admitted; each unfit state maps to its own error (`LicenseRequired`, `ModelIntegrity`, `ModelIncompatible`, `ResourceRejected`). `submit`/`submit_stream` then refuse any model that was not admitted; `unload_model` and `shutdown` release it. Without a registry, load/unload stay `AdapterIncompatible` and submit is not gated. This is CFA4's admission policy: the service loads weights lazily on the first request, so a real warm-up and memory residency are **Blocked** until a local GGUF is available. Tested with stub registries and the fake service only.
