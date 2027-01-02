# cfa4-audio-runtime-worker

Layer L4. Isolated process for the audio.cpp C ABI (ADR 0022, D2).

- `--backend mock` (default in tests): deterministic TTS/VAD/ASR/align, no model bytes interpreted, no network.
- `--backend native --lib /abs/path/libaudiocpp.so`: dynamic load, ABI major 0 and minor ≥ 7 (pinned v0.9.9 header is 0.7.0).
- Native: one loaded handle per model until `unload` / `shutdown`; the session is opened for the task of the run and replaced when the task changes.
- Native input keeps the rate and channels of its SHM segment. Alignment takes the transcript; `language` is passed to ASR and alignment without writing the `language` request option.
- Native results: `segments`, `words`, `speaker_turns` (samples of the input) and `language`, in the mock's JSON shape.
- Cancel: cooperative flag in the mock. v0.9.9 has no `audiocpp_cancel_session`, so the adapter ends the worker process.
- Crash isolation: `--allow-crash-test` is for tests only.
- R4.7: no download, no bundled Silero or other weights.

`unsafe` is confined to `src/sys.rs`.

## Check against the real library

`tests/native.rs` runs the native path against a C stand-in. With a local build of the pinned commit (`cmake -DAUDIOCPP_BUILD_C_API=ON`, target `audiocpp`) it also checks the ABI, the symbols and a refused model:

```sh
CFA4_AUDIOCPP_LIB=/abs/path/libaudiocpp.so cargo test -p cfa4-audio-runtime-worker --test native
```
