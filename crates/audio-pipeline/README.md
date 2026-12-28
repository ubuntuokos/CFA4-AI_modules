# cfa4-audio-pipeline

Layer L3. F4 / M2 of `CFA4-AUDIO-LAYER-MASTER-PLAN-001` FINAL 1.1: the P0 Voice and ASR vertical.

The crate orchestrates the isolated `audio.cpp` worker through `cfa4-audiocpp-adapter` (`InferenceRuntime`). It never downloads a model or runtime (R4.7), never bundles weights, and never writes PostgreSQL schema (`migrate.rs` and `#334` stay untouched).

- **ASR (Whisper):** worker transcript with `cfa4_time::Tick` segments, language detect or force. Hungarian ASR WER/CER is **not** measured here: the canonical host is `CFA4-AI-NYELVI-LEFEDETTSEG` **NY-4** (AC-18 / U4 / D7).
- **VAD (Silero):** speech intervals as `Tick`. The Silero weight is user-supplied; a missing file is refused.
- **TTS:** `hu` selects Piper `hu_HU-imre`; Kokoro-82M refuses `hu` (D3 / AC-19). Hungarian text goes through `cfa4-tts-text` (`Lang::Hu`) before the worker. Every run emits `AudioJobProvenance` (AC-17).
- **Forced alignment:** `cfa4-ai-align` CTC path when an emission matrix is given; otherwise worker word samples become `Tick` spans.
- **Media Intelligence (AC-24):** structured segments (`Tick`, language, text, source SHA-256, provenance id) plus SRT / WebVTT. No second database schema.
- **Languages (AC-29):** the 35 CFA4 codes, each marked `verified` / `supported` / `unsupported` per P0 engine. Nothing is assumed; F4 contract tests do not mark a language `verified`.
- **U5:** 12 GB VRAM / 16 GB RAM floor; below it there is no independent CPU AI path.

M6: `admit_clone_or_conversion` refuses Voice Clone / Voice Conversion without an active `human_only` consent and, for P1 rows, without the one-time licence acceptance (U1). Successful admission writes `consent_id` and `audit_hash` onto `AudioJobProvenance`. No clone inference and no model download in this crate.

M6 (2. kör): multi-track `VoiceStudioSession` with append-only takes (AC-16), `VoiceDesignSpec`, metadata-only `VoiceCapture`, `schedule_conlang_utterance` onto the timeline (AC-23), diarization JSON `cfa4.mi.audio.diarization.v1` (AC-24), offline separation/denoise provenance, and the Audio MCP `human_only` gate with a JCS audit chain (AC-25–AC-27, R5.12). `migrate.rs` and `#334` stay untouched.

Tests: `cargo test -p cfa4-audio-pipeline`.
