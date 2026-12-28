# cfa4-audiocpp-adapter

Layer L3. F2 of `CFA4-AUDIO-LAYER-MASTER-PLAN-001` (ADR 0022, ADR 0023).

`InferenceRuntime` over the isolated `cfa4-audio-runtime-worker`. No `unsafe`, no `libaudiocpp` load, no network, no model download (R4.7).

- SHM PCM: `/dev/shm/cfa4-ai-*` plus `.meta.json` (`sample_rate`, `channels`, interleaved `pcm-f32`).
- Hardware floor: default 12 GB VRAM / 16 GB RAM (`cfa4-runtime-supervisor` is the single source). Override with `CFA4_AI_VRAM_FLOOR_BYTES` / `CFA4_AI_RAM_FLOOR_BYTES`. Below the live floor `admit_ai` rejects.
- JobPhase mapping: `job_state_to_phase_name`.
- Crash isolation: the worker is a child process; a worker abort is `EngineCrashed`.

The native library is optional and is opened only inside the worker (`CFA4_AUDIOCPP_LIB` / `--lib`). Tests use `--backend mock`.

F3: `start_supervised` launches the worker through `cfa4-runtime-supervisor`; `record_provenance` writes AC-17 records. `AudioRuntime::start` also applies the supervisor U5 floor.
