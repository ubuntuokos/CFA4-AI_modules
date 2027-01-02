//! CFA4 model manager, phase MM-F1 (`docs/ai/CFA4-MODEL-MANAGER-001.md`; layer L2, no UI, no FFI,
//! no network, no `unsafe`).
//!
//! This crate is the registry (MM-F1) and the on-disk areas (MM-F2, [`location`]): what a model *is* (identity, pinned revision, artifacts, source,
//! licence, state) and how to find it. It never downloads. Download is a `cfa4-tasks` task type
//! that calls `cfa4-fetch` on the user's explicit command (plan §5); the store, staging and
//! quarantine areas (MM-F2) and the import steps (MM-F3) build on these types.
//!
//! Rules kept here:
//! - identity is the SHA-256 and the pinned revision, never a file name; `latest` is refused;
//! - the real format comes from the bytes, not the extension; pickle and HDF5 need the
//!   modelscan step before activation ([`ModelFormat::scan_required`]);
//! - the licence of weights and dataset warns and never blocks (owner decision 2026-11-07);
//! - a model that is not verified is never usable ([`ModelState::usable`]).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod acceptance;
pub mod adapter;
pub mod audio;
pub mod basalt;
pub mod behaviour;
pub mod catalog;
pub mod convert;
pub mod download;
pub mod error;
pub mod format;
pub mod gguf;
pub mod hash;
pub mod import;
pub mod license;
pub mod location;
pub mod manifest;
pub mod modelscan;
pub mod package;
pub mod record;
pub mod relocate;
pub mod run_approval;
pub mod safetensors;
pub mod shards;
pub mod state;
pub mod suggest;
pub mod support;
mod template;
pub mod translation;
pub mod view;

pub use acceptance::{Acceptance, Acceptances, Scope};
pub use audio::{
    AudioLanguageCoverage, P0_KOKORO_ID, P0_PIPER_HU_ID, P0_SILERO_ID, P0_WHISPER_ID, P1_F5_TTS_ID, P1_OMNIVOICE_ID, P1_QWEN3_TTS_ID, P1VoiceModelMeta,
    admit_audio_model, admit_p1_voice_model, p0_audio_catalog, p1_voice_model, p1_voice_models, refuse_auto_download, select_tts_model, verify_sha256,
};
pub use behaviour::{Behaviour, BehaviourLabel, ClaimSource};
pub use catalog::{Catalog, Filter};
pub use download::{DownloadPlan, PlannedFile, finish_download, finish_package, plan_download};
pub use error::ModelError;
pub use format::ModelFormat;
pub use gguf::{GgufReport, Verdict};
pub use hash::{Sha256Hex, sha256_file, sha256_reader};
pub use import::{Finding, ImportOutcome, Refusal, ScanOutcome, ScanOverride, Scanner, Severity, Verification, import_staged};
pub use license::{LicenseInfo, LicensePart, LicenseText};
pub use location::{Promoted, StoreLocation, Stores};
pub use manifest::{FileKind, FileRole, ManifestFile, ModelManifest};
pub use modelscan::{Confinement, ModelscanRunner, parse_report};
pub use record::{Artifact, ModelId, ModelRecord, Revision, Source};
pub use relocate::{Moved, move_all, move_model};
pub use run_approval::{RunApproval, RunApprovals};
pub use safetensors::SafetensorsReport;
pub use state::{ModelState, SourceStatus, SourceTrust};
pub use suggest::{Card, Suggestion, suggest};
pub use support::{Disposition, LeftOut, SupportReport};
pub use translation::{OPUS_MT_HU_EN_ID, OPUS_MT_HU_EN_REVISION, opus_mt_hu_en_file_url, opus_mt_hu_en_record, translation_catalog};
