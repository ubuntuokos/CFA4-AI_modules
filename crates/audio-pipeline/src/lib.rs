//! CFA4 AUDIO-LAYER F4 / M2: P0 Voice and ASR vertical (layer L3), plus the M6 clone gate,
//! Voice Studio, diarization/separation and the Audio MCP `human_only` gate.
//!
//! ASR (Whisper), VAD (Silero), TTS (Piper `hu_HU-imre` / Kokoro-82M), forced alignment
//! (`cfa4-ai-align`) and MI / subtitle export. Timestamps are [`cfa4_time::Tick`]. Models
//! are never downloaded and never bundled (R4.7). Hungarian ASR quality is owned by
//! [`lang::NY4_ASR_HOST`] (`CFA4-AI-NYELVI-LEFEDETTSEG` NY-4). Voice Clone / Voice Conversion
//! run only after [`clone::admit_clone_or_conversion`] (M6, AC-25). MCP `human_only` tools
//! are refused by [`mcp::evaluate_mcp_call`] (R5.12, AC-26).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

pub mod align;
pub mod clone;
pub mod error;
pub mod export;
pub mod hash;
pub mod lang;
pub mod mcp;
pub mod pipeline;
pub mod segment;
pub mod separation;
pub mod stem_packages;
pub mod stem_run;
pub mod stems;
pub mod tts;
pub mod voice_studio;

pub use clone::{CloneConsentProof, admit_clone_or_conversion, attach_consent_provenance};
pub use error::{PipelineError, Result};
pub use export::{caption_document, to_mi_json, to_srt, to_webvtt};
pub use lang::{CFA4_LANGUAGE_CODES, LanguageRow, NY4_ASR_HOST, SupportStatus, language_matrix, language_row};
pub use mcp::{AudioMcpAuditChain, AudioMcpCatalog, AudioMcpGate, AudioMcpTool, McpCallOutcome, McpGateError, evaluate_mcp_call, run_mcp_tool};
pub use pipeline::{ModelRef, PipelineCtx, PipelineOutput, align, detect_voice, p0_ids, refuse_download, synthesize, transcribe};
pub use segment::{MiPayload, SegmentKind, SpeechSegment, pcm_duration_ticks, samples_to_tick};
pub use separation::{
    AudioDenoiseRequest, AudioEnhanceResult, AudioSeparationRequest, AudioSeparationResult, AudioStem, AudioStemKind, DIARIZATION_SCHEMA,
    DiarizationIndexPayload, DiarizationSegment, mock_denoise, mock_diarize, mock_separate, refuse_network,
};
pub use stem_packages::{StemSourceFile, WEIGHTS_LICENSE, install_stem_package, load_stem_package};
pub use stem_run::{StemRun, StemRunner};
pub use stems::{
    CAPABILITY_DEREVERB, CAPABILITY_SEPARATE, CHUNK_SECONDS, CODE_COMMIT, StemDevice, StemError, StemInput, StemModel, StemModelFile, StemModelPackage,
    StemOperation, StemOutput, StemProfile, StemQuality, StemRequest, StemResponse, StemResult, StemSeparatorFile, WEIGHTS_REVISION,
};
pub use tts::{TtsChoice, prepare_hungarian, refuse_kokoro_hungarian, select_engine};
pub use voice_studio::{
    TakeOrigin, VoiceCapture, VoiceDesignSpec, VoiceStudioEvent, VoiceStudioSession, VoiceTake, VoiceTrack, mock_take, refuse_capture_download,
    schedule_conlang_utterance,
};
