# cfa4-ai-service

The separate AI service process of MAGNITUDE-RUNTIME-ADOPTION-001 (owner decision 2026-12-12): the editor never links the inference runtime, it talks to this process over loopback.

**Status: In Progress, not Verified.** Tested with the scripted mock runtime and real loopback sockets; not yet driven by the editor, and the real engine path is Blocked on a local GGUF.

- Start: `CFA4_AI_SERVICE_TOKEN=<32+ chars> cfa4-ai-service --installation <installation.json> --data-dir <dir> --revision <git> [--port N]`. The token is never an argument. It prints `CFA4_AI_SERVICE_READY {"port":N}`, and exits when stdin closes.
- Database (MR-25.3): found through `db.toml`; at start the vendor runtimes the hardware probe finds are recorded in the `ai` schema. Without a database everything else works as before.
- Binds `127.0.0.1` only; one request per connection; header 16 KiB, body 1 MiB, 16 connections, 10 s I/O timeout; no chunked input.
- Every route needs `Authorization: Bearer <token>` (constant-time compare) except `GET /health`.
- Routes: `GET /v1/status`, `POST /v1/runtime/start|stop`, `GET /v1/devices`, `GET /v1/models`, `POST /v1/models/register|load|unload|accept-license`, `POST /v1/infer`, `POST /v1/cancel`. Errors: `{"error":{"kind","message"}}`.
- `POST /v1/models/accept-license` records the user's licence acceptance for one model. It needs the service token, which only the editor engine holds, and the engine command `aiRuntime.acceptLicense` is `human_only` (R5.12), so accepting a licence stays a human decision in the GUI. Streaming (SSE) is not exposed yet.
