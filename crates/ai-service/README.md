# cfa4-ai-service

The separate AI service process of MAGNITUDE-RUNTIME-ADOPTION-001 (owner decision 2026-12-12): the editor never links the inference runtime, it talks to this process over loopback.

**Status: In Progress, not Verified.** Tested with the scripted mock runtime and real loopback sockets; not yet driven by the editor, and the real engine path is Blocked on a local GGUF.

- Start: `CFA4_AI_SERVICE_TOKEN=<32+ chars> cfa4-ai-service --installation <installation.json> --data-dir <dir> --revision <git> [--port N]`. The token is never an argument. It prints `CFA4_AI_SERVICE_READY {"port":N}`, and exits when stdin closes.
- Database (MR-25.3): found through `db.toml`; at start the vendor runtimes the hardware probe finds are recorded in the `ai` schema. Without a database everything else works as before.
- Binds `127.0.0.1` only; one request per connection; header 16 KiB, body 1 MiB, 16 connections, 10 s I/O timeout; no chunked input.
- Every route needs `Authorization: Bearer <token>` (constant-time compare) except `GET /health`.
- Routes: `GET /v1/status`, `POST /v1/runtime/start|stop`, `GET /v1/devices`, `GET /v1/models`, `POST /v1/models/register|load|unload|accept-license`, `POST /v1/infer`, `POST /v1/cancel`. Errors: `{"error":{"kind","message"}}`.
- ONNX jobs (`POST /v1/jobs/start|status|cancel`): the input is `data` in the body, or, for a tensor over the 1 MiB body limit, `data_file: {path, sha256}` (little-endian `f32`, absolute path). With `output_dir` (an existing absolute directory) the output is a file too: `{"shape", "dataFile": {"path", "sha256", "bytes"}}`. The caller owns both places and removes the files.
- A job starts its worker only with a reservation from the resource scheduler (RAM and, on a GPU, VRAM: the model size), taken after its turn and given back on every way out. Without room the job is `failed` with `resource_rejected`. The ledger covers this service process only; what other programs use is seen in the measured free memory.
- TensorRT engine cache (MR-29 c): what ONNX Runtime builds is packed into `${XDG_CACHE_HOME:-~/.cache}/cfa4/engines/nvidia/<key>/engine.bundle` (0700) and recorded in `ai.engine_cache` (size, SHA-256; 20 GiB limit, least recently used first). A later job loads it only after the check passes; a damaged entry is built again. The key covers the model, the input shape, ONNX Runtime, TensorRT, the driver and the GPU model. The report's `diagnostics` says what happened, also when the cache is off (for example when the TensorRT version cannot be told from `ldconfig`). **Tested with a stand-in worker; not yet with a real TensorRT.**
- `POST /v1/models/accept-license` records the user's licence acceptance for one model. It needs the service token, which only the editor engine holds, and the engine command `aiRuntime.acceptLicense` is `human_only` (R5.12), so accepting a licence stays a human decision in the GUI. Streaming (SSE) is not exposed yet.
