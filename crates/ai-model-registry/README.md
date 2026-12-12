# cfa4-ai-model-registry

`LocalModelRegistry`: the `ModelRegistry` of `cfa4-ai-runtime-api` for **user-supplied local files** (MAGNITUDE-F3).

- Registration needs `user_installed`, an absolute path without `..`, an existing regular file; `source_uri` is never opened.
- `inspect` derives the state each time: `MissingFiles`, `HashMismatch` (size or SHA-256), `LicensePending`, else `Ready`. The hash is cached per (size, mtime).
- `accept_license` is the explicit user acceptance; automation must not call it (UI gesture only).
- `assess` is a size-based heuristic (`Heuristic` confidence, +20 % overhead, no VRAM without a device). The engine's own assessment replaces it in F4.
- `unregister` removes only the entry, never the file. At most 1024 models.

Not in F3: persistence, mapping into the `cfa4-ai-models` catalogue (download-centric records), real load/unload (needs a local GGUF and the engine; Blocked until a model is supplied).
