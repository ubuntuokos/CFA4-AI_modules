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

## `ai.comfy.repair` `{"dir": <chosen>}`
Restores changed or missing sources (compared with the hash-verified archive), the model paths and the token node; moves foreign files to `quarantine/`. It never downloads. A changed archive or lock, or a missing environment, is reported as `broken` and needs a reinstall with the user's approval. The installed Python packages are not verified one by one.

## Tests
`cargo test -p cfa4-ai-comfy` uses fake sources and a loopback stand-in. A real ComfyUI: `tests/real.rs` (ignored; its header says how). The run on the reference machine with a GPU is gate CU-F6.
