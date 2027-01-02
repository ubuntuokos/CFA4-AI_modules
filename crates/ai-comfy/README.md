# cfa4-ai-comfy

Gates CU-F1, CU-F2 and CU-F4 of `CFA4-COMFYUI-001` (ADR-0008 §11). **Status: In Progress, not Verified:** see [`docs/ai/comfyui.md`](../../docs/ai/comfyui.md).

- `pin`: the pinned release (`comfy-pin.toml`: tag, commit, archive SHA-256, size, licence, lock hash); `latest`, branches and foreign sources are refused. No real pin ships yet: it is recorded when the first verified download is made.
- `approval`: the user's one-time approval of exactly one pin (R5.12, `HumanGesture`).
- `install`: approval first, then staging, SHA-256 and size check, one rename; never overwrites; no network code (a `Source` trait).
- `extract`, `repair`: bounded unpacking; `ai.comfy.repair` compares the sources with the verified archive, rewrites CFA4's files and moves foreign files to `quarantine/`.
- `config`, `supervise`: model paths, start arguments, the token check node, the supervised process.
- `uv`: builds the environment from the hashed lock, for an approved pin only.
- `state`: install state moves.
- `workflow`: import of an API-format workflow, bounded and checked against `/object_info` (unknown node, broken link, cycle, model path, missing model as a suggestion; nothing is downloaded).
- `nodes`: the fixed list of allowed custom nodes (empty for now); a node is loaded only while its folder hash matches.
- `capability`: node class to capability id, shared with the worker adapter.

Not here yet: the real HTTPS source, a real pin and lock, the Qt6 windows (CU-F5).
