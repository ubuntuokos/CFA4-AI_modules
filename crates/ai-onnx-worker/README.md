# cfa4-ai-onnx-worker

Layer L4. AI-F2, work package WP3 (ADR-0008 F2: "az ONNX Runtime worker egy egyszerű tesztmodellel"). Status: **In Progress** (tested on a tiny `Relu` model made in the test; no real capability model, no GPU).

The worker process for [`cfa4-ai-workers`](../ai-workers/README.md): `cfa4-ai-onnx-worker` speaks the JSON-lines protocol on stdin/stdout and runs **one dense `f32` tensor** through one ONNX model on the **CPU** with `tract` (pure Rust, MIT OR Apache-2.0, already used by the Silero VAD). Owner choice D-F2-1: `tract` for the F2 test worker; the CUDA path (`ort`) is a later, measured decision (F4).

With the `onnxruntime` feature the input may name a `provider`: `cpu`, `cuda`, `tensorrt` or `migraphx` (ADR-0021, `ORT_DYLIB_PATH` and `ORT_DYLIB_SHA256`). A GPU provider is registered alone and the CPU fallback is off: what it cannot run is an error. `tensorrt` runs in FP32 and needs the user's own TensorRT and CUDA libraries. With `engineCacheDir` (an existing absolute directory the host picks from the `ai.engine_cache` key) the compiled engine is saved there and reloaded by the next process; without it every load builds the engine and the report's `diagnostics` says so. Measured on the RTX A4000 (MR-19): the engine reloads from the cache in ~2.6 s instead of ~6 s; see the Gazda issue of the MR-19 PR. The CPU library is loaded through the checked file descriptor (`/proc/self/fd/N`). ONNX Runtime finds its provider libraries only beside the path it was loaded from, so for the pinned GPU package (`CFA4_ONNXRUNTIME_GPU_*` in `packaging/onnxruntime-version.env`) the library and its providers are copied to `${XDG_CACHE_HOME:-~/.cache}/cfa4/onnxruntime/<package>` (mode 0700), each copy is checked against its pinned SHA-256 and loaded from there (MR-29 a). Another GPU build of ONNX Runtime is not pinned and its CUDA and TensorRT providers do not start. **This loading has not yet been run on a GPU.**

With the `openvino` feature the input may name `openvino` (Intel GPU) or `openvino-cpu` (ADR-0033, `OPENVINO_LIB_PATH` and `OPENVINO_LIB_SHA256`, versions in `packaging/openvino-version.env`). ONNX and OpenVINO IR models run; for IR the weights are given as `"weights": {"path", "sha256"}`. The device is named and there is no fallback. Tested on the CPU device only; **nothing has run on a GPU**.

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
