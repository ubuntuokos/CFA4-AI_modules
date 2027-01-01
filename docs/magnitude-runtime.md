# Magnitude inference runtime (optional, experimental)

Status: **In Progress, not Verified** (project CFA4-MAGNITUDE-RUNTIME-ADOPTION-001, F8 documentation). Nothing here is production-ready; no acceptance criterion is claimed beyond the evidence in `https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-MAGNITUDE-AC-EVIDENCE-2026-12-12.md`.

Hungarian user guide: [`magnitude-runtime.hu.md`](magnitude-runtime.hu.md).

## What it is

A separate, optional local process. The editor never links the engine: it starts `cfa4-ai-service` (this repo, `crates/ai-service`), which supervises the pinned Magnitude inference binary (`packaging/magnitude-version.env`, upstream commit `4df9fb68`, Apache-2.0). It listens on `127.0.0.1` only, needs a random bearer token that only the editor engine holds, and has no downloader, telemetry or cloud path. The GUI reaches it only through the `aiRuntime.*` engine commands (CFA4-editor `docs/ai-runtime.md`).

## Install (build from source, no prebuilt binary yet)

1. `scripts/dev/build-magnitude.sh` builds the pinned upstream source (Rust 1.91.1) into `CFA4_MAGNITUDE_OUT`. The build is **not reproducible** (measured), so `CFA4_MAGNITUDE_BINARY_SHA256` stays empty until an artefact is published.
2. `cargo build --release -p cfa4-ai-service`.
3. Point the editor at them: `CFA4_AI_SERVICE=<path to cfa4-ai-service>` and `CFA4_MAGNITUDE_INSTALLATION=<path to installation.json>`. Without both, the editor reports `notInstalled` and nothing runs.
4. Settings, Local AI, Inference Runtime: confirm the expert warning, then enable. Models are registered from a local path only; a model needing a licence stays unusable until the user accepts it in the GUI (a `human_only` step).

## Rollback and switching off

- Disable in the Settings page, or run `aiRuntime.stop`: the service stops, and after 5 s it is killed.
- Remove the two environment variables: the editor returns to `notInstalled`. No project data, database or setting depends on the runtime, so nothing needs migrating.
- Delete the build output directory and the `cfa4-ai-service` binary to uninstall. The editor works unchanged without them.
- Build flag (AC-13): `cfa4-ai-service` has a cargo feature `magnitude`, on by default so packaged builds keep `--installation`. `cargo build -p cfa4-ai-service --no-default-features` builds the service with no Magnitude code at all (`cargo tree` lists no `cfa4-magnitude-adapter`); it then refuses `--provider magnitude` with an error, and the local language model provider works as before.
- No silent fallback: a chosen provider that is missing or fails is an error, never replaced by another (plan 10.1). `crates/ai-service/tests/optional_magnitude.rs` covers this with the real binary, with and without the feature.

## Distribution notices (AC-17 preparation)

The first release does not ship the engine. The notices are prepared so that any later package carries them:
`NOTICE`, `ATTRIBUTION.md` and `packaging/linux/copyright` have the Magnitude (Apache-2.0, Copyright 2026 Magnitude AI Inc.) entry, and `packaging/linux/magnitude/` holds the unmodified upstream licence text and CFA4's notice (the pinned commit has no upstream NOTICE file). `deny.toml` records the decision on the 7 open RustSec advisories of the upstream lockfile. Still open before any package ships the engine: the binary SHA-256 pin, the CycloneDX SBOM of the shipped binary, and copying these files into the package.

## Known limitations

- No real-model inference has been run (no local GGUF in the test environment); only fake/contract tests and the real service's lifecycle, health and device list are Verified.
- No GPU/Vulkan path (no hardware); only the CPU device is listed. No CUDA in the first release.
- Egress is checked and enforced after the fact, not prevented: `RunningService::enforce_egress` (`cfa4-runtime-supervisor`, `egress.rs`) reads the kernel's socket tables for the service's descriptors and kills the service when one is bound to or connected to a non-loopback address (a wildcard bind counts: it is reachable from outside). The adapter runs it before every call to the service and then reports the runtime `Failed` with code `egress_violation`. A packet can leave between two checks; prevention needs a network namespace or a cgroup firewall, which cannot be tried on the real service yet. Tests: table fixtures (IPv4, IPv6, mapped loopback, hostile text) and a fake service that listens on `0.0.0.0` and is killed. `scripts/dev/check-egress.sh -- <command>` stays as the whole-run check (empty network namespace under `strace -f`); the run against the real service and a real model is still open (`deferred-physical-tests.md`).
- The upstream lockfile has 7 open RustSec advisories after `cargo update`; the pin is unchanged and this is recorded in the F7 report.
- Synchronous commands only; the queue, priority, retry and resource admission belong to the editor's task system (ACS-6, another project).
- No SSE streaming in the service yet; no crash auto-restart.

## Fuzzing the service's request handling (AC-10)

The `ai_service_request` target in `fuzz/` drives `cfa4-ai-service`'s HTTP reader on raw bytes and, with the first byte choosing method and route, the JSON routes on the rest as an authorised request against the scripted mock runtime (no inference engine, no network). `cd fuzz && CFA4_FUZZ_SMOKE_ONLY=ai_service_request cargo test --lib --release` is the stable smoke run; `cargo +nightly fuzz run ai_service_request` the coverage-guided one (the nightly workflow picks it up with the other targets). `server::read_request` is public for this; `tests/service.rs` holds the regression test for the limits (header 16 KiB, body 1 MiB). The `magnitude_adapter_input` target does the same for the adapter's inputs: the first byte picks the parser (HTTP reply with the chunk decoder in pieces, stream event with completion body and status mapping, hardware report), the rest is the reply a misbehaving local service could send (`cfa4_magnitude_adapter::fuzz_support`, hidden from the API). Run: `cd fuzz && CFA4_FUZZ_SMOKE_ONLY=magnitude_adapter_input cargo test --lib --release`. What is still open for AC-10: prevention of outbound traffic on the real run and the S0–S7 sign-off (physical, deferred).
