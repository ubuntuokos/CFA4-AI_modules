# cfa4-ai-onnx-worker

Layer L4. AI-F2, work package WP3 (ADR-0008 F2: "az ONNX Runtime worker egy egyszerű tesztmodellel"). Status: **In Progress** (tested on a tiny `Relu` model made in the test; no real capability model, no GPU).

The worker process for [`cfa4-ai-workers`](../ai-workers/README.md): `cfa4-ai-onnx-worker` speaks the JSON-lines protocol on stdin/stdout and runs **one dense `f32` tensor** through one ONNX model on the **CPU** with `tract` (pure Rust, MIT OR Apache-2.0, already used by the Silero VAD). Owner choice D-F2-1: `tract` for the F2 test worker; the CUDA path (`ort`) is a later, measured decision (F4).

`run` input: `{"modelPath", "modelSha256", "licenseAccepted", "shape", "data"}`; output `{"shape", "data"}`.

A tensor that does not fit in one protocol line (1 MiB; an image) travels as a file of little-endian `f32` values without a header (CFA4-SPATIAL-MOTION-INTELLIGENCE-001 K-9):

- input: `"dataFile": {"path", "sha256"}` instead of `data`. The path is absolute, a regular file of exactly four bytes per element, and the hash is checked on the bytes that are used;
- output: with `"outputDir"` (an existing absolute directory) the result is `{"shape", "dataFile": {"path", "sha256", "bytes"}}`, written as `<sha256>.f32` through a temporary file and a rename;
- the worker never deletes these files; the host owns both places.

- The model file is read once, its SHA-256 is checked and **the same bytes** are loaded (`model_integrity` on any mismatch, missing file or unloadable model).
- `licenseAccepted` must be `true` (`license_missing`). The worker cannot know the user's acceptance itself: the Job Manager sets the flag only from `ai.license_acceptance`.
- Hostile input: unknown fields refused, rank ≤ 8, element count ≤ 16 Mi with checked multiplication, model ≤ 1 GiB, non-finite output refused (`invalid_request` / `worker_crash`).
- The plan stays resident for the next run with the same hash and shape. A panic in a run answers `worker_crash` and the worker keeps serving.
- No socket, no download, no `unsafe`. A `cancel` during a run is read after the result and ignored (runs are short; the supervisor kills after its grace period).

Test: `cargo test -p cfa4-ai-onnx-worker` (the end-to-end test starts the real binary through the real supervisor; the fixture model is generated in the test, nothing binary is committed).
