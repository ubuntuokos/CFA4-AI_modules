# Managed ComfyUI

CFA4 installs and runs ComfyUI (GPL-3.0, downloaded separately, own process) in a directory the user chose. Code: `crates/ai-comfy`.

## Directory (`<chosen>/comfyui/`)
| Path | Content |
|---|---|
| `ComfyUI-<tag>.tar.gz` | the verified source archive |
| `app-<tag>/` | unpacked sources |
| `env/` | `requirements.lock` (hashed) and `venv/` |
| `extra_model_paths.yaml`, `custom_nodes/cfa4_token/` | written by CFA4 |
| `install.json`, `approvals.json` | pin, model store, the user's approval |
| `user/`, `temp/`, `input/`, `output/` | ComfyUI's own data |
| `quarantine/` | foreign files moved aside by repair, never deleted |

## Running
Loopback only, a random port, `--offline`, a cleared environment. ComfyUI has no authentication of its own, so CFA4 adds one small custom node (`cfa4_token`) that refuses every HTTP and WebSocket request without the per-run token. The supervisor counts ComfyUI as ready only if it answers `401` without the token and `200` with it; otherwise it stops the process. A crash is an error value; restarts are limited.

## Workflows and custom nodes
A workflow is imported in ComfyUI's API format (at most 4 MiB and 2000 nodes). Before anything is queued it is checked against `/object_info`: unknown node types, links that point nowhere, cycles and model paths leaving the store are refused (`invalid_input`). A model ComfyUI does not have gives `model_missing`, and the check returns a suggestion (file and model folder); CFA4 never downloads it by itself.

A custom node is arbitrary code. Only nodes of the fixed list (`crates/ai-comfy/assets/custom-nodes.toml`, empty for now) are loaded, and only while the folder hashes to the listed value; `repair` moves everything else to `quarantine/`.

## `ai.comfy.repair` `{"dir": <chosen>}`
Restores changed or missing sources (compared with the hash-verified archive), the model paths and the token node; moves foreign files to `quarantine/`. It never downloads. A changed archive or lock, or a missing environment, is reported as `broken` and needs a reinstall with the user's approval. The installed Python packages are not verified one by one.

## Adapter worker
`workers/comfy-adapter` (`cfa4-comfy-adapter`) connects ComfyUI to the AI worker protocol. The host starts the supervisor, then the adapter with `CFA4_AI_SOCKET`, `CFA4_COMFY_PORT`, `CFA4_COMFY_TOKEN`, `CFA4_COMFY_INPUT` and `CFA4_COMFY_OUTPUT` in its environment.

| Message | Meaning |
|---|---|
| `caps.impls` | `comfy-workflow` and one `comfy-<node class>` capability per node of `/object_info`; only `comfy-workflow` runs |
| `run.params` | `workflow` (API format), optional `files` `{name: absolute path}`, copied into `input/` for the run (an existing name is never overwritten) |
| `run.outputs.info` | `json` buffer, receives `{"files": [absolute paths in output/]}`; `run.inputs` stays empty |
| `cancel` | `/interrupt` and removal from the queue |
| `unload` | `/free` |
| `error.code` | `oom`, `invalid_input` (refused workflow or request), `model_missing`, `model_error`, `crash` (ComfyUI gone), `cancelled`, `unsupported` |

One job at a time. Everything ComfyUI answers is bounded and checked; output paths outside `output/` are refused.

## Tests
`cargo test -p cfa4-ai-comfy` uses fake sources and a loopback stand-in. A real ComfyUI: `tests/real.rs` (ignored; its header says how). `cargo test -p cfa4-comfy-adapter` runs the adapter against a mock server; its `tests/real.rs` (ignored) runs a model-free workflow on a real installation. The run on the reference machine with a GPU is gate CU-F6.
