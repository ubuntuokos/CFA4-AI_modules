# cfa4-audio-pipeline

Layer L3. F4 / M2 of `CFA4-AUDIO-LAYER-MASTER-PLAN-001` FINAL 1.2: the P0 Voice and ASR vertical.

The crate never downloads a model or runtime (R4.7), never bundles weights, and never writes PostgreSQL schema (`migrate.rs` and `#334` stay untouched).

- **ASR (Whisper):** audio.cpp worker transcript with `cfa4_time::Tick` segments, language detect or force. Hungarian ASR WER/CER is **not** measured here: the canonical host is `CFA4-AI-NYELVI-LEFEDETTSEG` **NY-4** (AC-18 / U4 / D7). Model choice is `RoutePort` (`audio.asr`).
- **VAD (Silero):** existing `cfa4-speech` **tract** path (K3). Speech intervals as `Tick`. The Silero weight is user-supplied; a missing or hash-mismatched file is refused. The audio.cpp worker is not the VAD runner.
- **TTS:** `RoutePort` (`audio.tts` / AU-010) chooses the model (K5). `hu` is Piper `hu_HU-imre` on the existing **ort** `cfa4-piper-worker` process (K3). Kokoro-82M refuses `hu`. English Kokoro stays on the previous candle / runtime path. Hungarian text goes through `cfa4-tts-text` (`Lang::Hu`) before the Piper worker. Every run emits `AudioJobProvenance` (AC-17). There is no second Piper runner.
- **Forced alignment:** `cfa4-ai-align` CTC path when an emission matrix is given; otherwise worker word samples become `Tick` spans.
- **Foley / SFX:** `select_foley` asks `RoutePort` (`sfx_gen`). Mock separation stays offline.
- **Media Intelligence (AC-24):** structured segments (`Tick`, language, text, source SHA-256, provenance id) plus SRT / WebVTT. No second database schema.
- **Languages (AC-29):** the 35 CFA4 codes, each marked `verified` / `supported` / `unsupported` per P0 engine. Nothing is assumed; F4 contract tests do not mark a language `verified`.
- **K4 floor:** adjustable AI hardware floor (default 12 GB VRAM / 16 GB RAM); this crate does not change it.

**K5 Adapter Registry (`cfa4.adapter/v1`):** the registry lives in CFA4-editor `crates/adapters`. It is **not** in this repository. Copying it here or building a second registry is refused. What is still missing for a full K5 bind: the editor registry must list the audio, TTS, STT and Foley adapters as `cfa4.adapter/v1` entries, and the editor host must feed those entries into the existing `RoutePort` (`ai.route.explain`, `ai.route.prefer`). This crate binds selection to `RoutePort` only.

M6: `admit_clone_or_conversion` refuses Voice Clone / Voice Conversion without an active `human_only` consent and, for P1 rows, without the one-time licence acceptance (U1). Successful admission writes `consent_id` and `audit_hash` onto `AudioJobProvenance`. No clone inference and no model download in this crate.

M6 (2. kör): multi-track `VoiceStudioSession` with append-only takes (AC-16), `VoiceDesignSpec`, metadata-only `VoiceCapture`, `schedule_conlang_utterance` onto the timeline (AC-23), diarization JSON `cfa4.mi.audio.diarization.v1` (AC-24), offline separation/denoise provenance, and the Audio MCP `human_only` gate with a JCS audit chain (AC-25–AC-27, R5.12). The parallel Voice Studio MCP entry is `voice.render` (VS-0); it is not `human_only`. `audio.tts.synthesize` stays the existing TTS panel entry. `voice.voices`, `voice.preview` and `voice.alignToTranscript` are not added here: those engine commands are not in this crate yet (K2 / VS-1…VS-5). `migrate.rs` and `#334` stay untouched.

Tests: `cargo test -p cfa4-audio-pipeline`.
