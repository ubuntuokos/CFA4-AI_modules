# cfa4-magnitude-adapter

Layer L3. F2 of CFA4-MAGNITUDE-RUNTIME-ADOPTION-001. Status: **In Progress**.

Implements `cfa4-ai-runtime-api` (`RuntimeProviderFactory`, `InferenceRuntime`) over the pinned Magnitude service started by `cfa4-runtime-supervisor`. No upstream type leaves the crate; the service is reached only through the supervisor's loopback origin with the private token (own bounded HTTP/1.1 GET, loopback only).

**Verified (2026-12-11, CPU-only host, no model):** `probe` (identity, API version 2), `start` → `Ready`, `health`, `enumerate_devices` (maps the real `/api/v1/hardware` shape; CUDA and Vulkan reported unavailable on this host), `shutdown` → `Stopped` (`tests/real_service.rs`, needs `CFA4_MAGNITUDE_INSTALLATION`; skipped otherwise).

**Not implemented, and the adapter says so** (`RuntimeError::AdapterIncompatible`): model load/unload, `submit`, `submit_stream`, `cancel_job` (F3/F4). `supported_tasks` lists only text and chat generation, shown as Experimental until F4 verifies them.

Test: `cargo test -p cfa4-magnitude-adapter`; with the real service: `CFA4_MAGNITUDE_INSTALLATION=…/installation.json cargo test -p cfa4-magnitude-adapter --test real_service`.

## F4: inference (status: In Progress, not Verified)

`submit`, `submit_stream`, `cancel_job` map to `POST /v1/chat/completions` (text and chat only; files, structured output and other tasks are refused with `ModelIncompatible`). A stream always ends with exactly one `Final` chunk or one error; cancellation (the caller's token or `cancel_job`) and the deadline close the socket. `tests/fake_service.rs` proves this against a FAKE service. Nothing is verified against the real engine and a real model: that needs a local GGUF (Blocked), and `load_model`/`unload_model` stay `AdapterIncompatible` until then.
