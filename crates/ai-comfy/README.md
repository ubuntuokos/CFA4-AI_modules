# cfa4-ai-comfy

Gate CU-F1 of `CFA4-COMFYUI-001` (ADR-0008 §11). **Status: In Progress, not Verified:** tested with a fake source; no real ComfyUI download or run yet (CU-F6).

- `pin`: the pinned release (`comfy-pin.toml`: tag, commit, archive SHA-256, size, licence, lock hash); `latest`, branches and foreign sources are refused. No real pin ships yet: it is recorded when the first verified download is made.
- `approval`: the user's one-time approval of exactly one pin (R5.12, `HumanGesture`).
- `install`: approval first, then staging, SHA-256 and size check, one rename; never overwrites; no network code (a `Source` trait).
- `state`, `uv`: install state moves; the `uv` command line (built only, run in CU-F2).

Not here yet: archive extraction and running `uv` (CU-F2), the real HTTPS source, the Qt6 window (CU-F5).
