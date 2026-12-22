# cfa4-audio-runtime-worker

Layer L4. Isolated process for the audio.cpp C ABI (ADR 0022, D2).

- `--backend mock` (default in tests): deterministic TTS/VAD/ASR/align, no model bytes interpreted, no network.
- `--backend native --lib /abs/path/libaudiocpp.so`: dynamic load, ABI major 0 and minor ≥ 7 (pinned v0.9.9 header is 0.7.0).
- Persistent session until `unload` / `shutdown`.
- Cancel: cooperative flag; mock run stops. v0.9.9 has no `audiocpp_cancel_session`.
- Crash isolation: `--allow-crash-test` is for tests only.
- R4.7: no download, no bundled Silero or other weights.

`unsafe` is confined to `src/sys.rs`.
