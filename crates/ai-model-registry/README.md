# cfa4-ai-model-registry

`LocalModelRegistry`: the `ModelRegistry` of `cfa4-ai-runtime-api` for **user-supplied local files** (MAGNITUDE-F3).

- Registration needs `user_installed`, an absolute path without `..`, an existing regular file; `source_uri` is never opened. Audio capabilities (`tts`/`asr`/`vad`/…) require a SHA-256 pin; a missing hash is refused. Formats include `ggml` for Whisper.
- `inspect` derives the state each time: `MissingFiles`, `HashMismatch` (size or SHA-256), `LicensePending`, else `Ready`. Every inspect re-hashes the file.
- Adapter over `cfa4-ai-models` (plan `CFA4-MAGNITUDE-RUNTIME-ADOPTION-001` chapter 7, O1): each file is one `ModelRecord` (id, pinned `local-<hash12>` revision, SHA-256 identity; a missing hash is taken from the file at registration; formats gguf/onnx/safetensors; ids follow the model manager's rules). An unknown or missing licence asks for acceptance and never blocks.
- `accept_license` is the explicit user acceptance and the only one: it is stored in `cfa4_ai_models::Acceptances` (per model and weight hash). A caller cannot pre-accept (`accepted_license` is ignored on registration); `unregister` forgets the acceptance. Automation must not call it (`human_only`, UI gesture only).
- `assess` is a size-based heuristic (`Heuristic` confidence, +20 % overhead, no VRAM without a device). The engine's own assessment replaces it in F4.
- `unregister` removes only the entry, never the file. At most 1024 models.

`manifest` (CFA4-MODEL-MANAGER-001 13.3): reads the installed workers' TOML manifests from `<prefix>/share/cfa4/workers` and `$XDG_DATA_HOME/cfa4/workers` (the packaged one wins a repeated `capability.id` + `impl`), at most 256 files of 1 MiB; a bad one is skipped with its reason; nothing is run or downloaded. `models.catalog.list` shows them under `installed`.

`route` (13.3): the `RoutePort` of `cfa4-ai-jobs`. Every installed implementation of a capability gets a reason code (language, model via `prepare_model`, a dry run of the ACS planner over its validated paths), in a fixed order without a score; a pinned one that cannot run gets no substitute; `Selection::record` is the job's `route_decision` (at most 64 KiB). A manifest without validated `paths` is never assumed to fit. It runs, reserves and downloads nothing.

Not in F3: persistence, the `cfa4-ai-models` catalogue and download, real load/unload (needs a local GGUF and the engine; Blocked until a model is supplied).
