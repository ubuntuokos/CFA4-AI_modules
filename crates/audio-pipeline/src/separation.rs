//! Diarization, source separation and denoise/enhance contracts (AC-24, M6).
//!
//! Payloads are JSON for `cfa4-mi` / pgvector. There is no SQL and no network (AC-09).
//! Mock runners are offline and worker-isolated: they hash inputs and never download a model.

use cfa4_ai_jobs::AudioJobProvenance;
use cfa4_time::Tick;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{PipelineError, Result};
use crate::hash::sha256_hex;
use crate::voice_studio::{check_sha256, check_text};

/// MI schema for speaker segments. Indexers consume this JSON; this crate writes no table.
pub const DIARIZATION_SCHEMA: &str = "cfa4.mi.audio.diarization.v1";

/// Offline / worker-isolated execution: no outbound network (AC-09).
pub const WORKER_ISOLATED_OFFLINE: bool = true;

/// One speaker span. Times are [`Tick`]. Confidence is milli-units 0..=1000 (no float).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiarizationSegment {
    pub speaker_id: String,
    pub start_tick: Tick,
    pub end_tick: Tick,
    pub confidence_milli: u16,
}

impl DiarizationSegment {
    pub fn validate(&self) -> Result<()> {
        check_text("speaker_id", &self.speaker_id).map_err(|e| PipelineError::Separation(e.to_string()))?;
        if self.end_tick.0 <= self.start_tick.0 {
            return Err(PipelineError::Separation("diarization end_tick must be after start_tick".into()));
        }
        if self.confidence_milli > 1_000 {
            return Err(PipelineError::Separation("confidence_milli must be 0..=1000".into()));
        }
        Ok(())
    }
}

/// Indexable diarization payload (`cfa4.mi.audio.diarization.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiarizationIndexPayload {
    pub schema_version: String,
    pub source_sha256: String,
    pub provenance_id: String,
    pub segments: Vec<DiarizationSegment>,
}

impl DiarizationIndexPayload {
    pub fn new(source_sha256: String, provenance_id: String, segments: Vec<DiarizationSegment>) -> Result<Self> {
        check_sha256(&source_sha256)?;
        check_text("provenance_id", &provenance_id).map_err(|e| PipelineError::Separation(e.to_string()))?;
        if segments.is_empty() {
            return Err(PipelineError::Separation("diarization needs at least one segment".into()));
        }
        for seg in &segments {
            seg.validate()?;
        }
        Ok(Self { schema_version: DIARIZATION_SCHEMA.into(), source_sha256, provenance_id, segments })
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema_version != DIARIZATION_SCHEMA {
            return Err(PipelineError::Separation("schema_version must be cfa4.mi.audio.diarization.v1".into()));
        }
        Self::new(self.source_sha256.clone(), self.provenance_id.clone(), self.segments.clone()).map(|_| ())
    }
}

/// Stem labels for source separation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioStemKind {
    Vocals,
    Dialogue,
    Music,
    Effects,
    Ambience,
    Drums,
    Bass,
    Other,
    Reverb,
}

impl AudioStemKind {
    pub fn token(self) -> &'static str {
        match self {
            Self::Vocals => "vocals",
            Self::Dialogue => "dialogue",
            Self::Music => "music",
            Self::Effects => "effects",
            Self::Ambience => "ambience",
            Self::Drums => "drums",
            Self::Bass => "bass",
            Self::Other => "other",
            Self::Reverb => "reverb",
        }
    }
}

/// Separation request. The source hash is identity; the original media is not overwritten.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSeparationRequest {
    pub job_id: String,
    pub source_sha256: String,
    pub stems: Vec<AudioStemKind>,
    pub model_id: String,
    pub model_version: String,
}

/// One separated stem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioStem {
    pub kind: AudioStemKind,
    pub sha256: String,
}

/// Separation result with per-stem SHA-256 and provenance (AC-17).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSeparationResult {
    pub stems: Vec<AudioStem>,
    pub provenance: AudioJobProvenance,
    pub worker_isolated: bool,
    pub network_used: bool,
}

/// Denoise / dereverb / dialogue-enhance levels, 0..=100.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDenoiseRequest {
    pub job_id: String,
    pub source_sha256: String,
    pub denoise_level: u8,
    pub dereverb_level: u8,
    pub dialogue_enhance_level: u8,
    pub model_id: String,
    pub model_version: String,
}

/// Enhance result with provenance. Offline, worker-isolated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioEnhanceResult {
    pub output_sha256: String,
    pub provenance: AudioJobProvenance,
    pub worker_isolated: bool,
    pub network_used: bool,
}

/// Refuses any network fetch during separation or denoise (AC-09, R4.7).
pub fn refuse_network() -> Result<()> {
    Err(PipelineError::AutoDownloadRefused)
}

/// Offline mock diarization: deterministic two-speaker split of `[0, duration)`.
pub fn mock_diarize(source_sha256: &str, duration: Tick, provenance_id: &str) -> Result<DiarizationIndexPayload> {
    check_sha256(source_sha256)?;
    if duration.0 <= 0 {
        return Err(PipelineError::Separation("duration_tick must be positive".into()));
    }
    let mid = Tick(duration.0.checked_div(2).unwrap_or(0));
    if mid.0 <= 0 {
        return Err(PipelineError::Separation("duration_tick is too short to split".into()));
    }
    let segments = vec![
        DiarizationSegment { speaker_id: "spk-a".into(), start_tick: Tick::ZERO, end_tick: mid, confidence_milli: 900 },
        DiarizationSegment { speaker_id: "spk-b".into(), start_tick: mid, end_tick: duration, confidence_milli: 880 },
    ];
    DiarizationIndexPayload::new(source_sha256.to_owned(), provenance_id.to_owned(), segments)
}

/// Offline mock separation. Each stem hash is derived from the source; the source is unchanged.
pub fn mock_separate(req: &AudioSeparationRequest, created_at: DateTime<Utc>) -> Result<AudioSeparationResult> {
    check_text("job_id", &req.job_id).map_err(|e| PipelineError::Separation(e.to_string()))?;
    check_sha256(&req.source_sha256)?;
    check_text("model_id", &req.model_id).map_err(|e| PipelineError::Separation(e.to_string()))?;
    check_text("model_version", &req.model_version).map_err(|e| PipelineError::Separation(e.to_string()))?;
    if req.stems.is_empty() {
        return Err(PipelineError::Separation("separation needs at least one stem".into()));
    }
    let mut stems = Vec::new();
    let mut hasher_src = String::new();
    for kind in &req.stems {
        let sha = sha256_hex(format!("mock-stem-v1\nsource={}\nkind={}\n", req.source_sha256, kind.token()).as_bytes());
        hasher_src.push_str(&sha);
        stems.push(AudioStem { kind: *kind, sha256: sha });
    }
    let output_sha256 = sha256_hex(hasher_src.as_bytes());
    let provenance = provenance_row(
        &req.job_id,
        &req.source_sha256,
        &output_sha256,
        &req.model_id,
        &req.model_version,
        json!({ "capability": "separate", "stems": req.stems.iter().map(|s| s.token()).collect::<Vec<_>>() }),
        created_at,
    )?;
    Ok(AudioSeparationResult { stems, provenance, worker_isolated: WORKER_ISOLATED_OFFLINE, network_used: false })
}

/// Offline mock denoise / dereverb / dialogue enhance.
pub fn mock_denoise(req: &AudioDenoiseRequest, created_at: DateTime<Utc>) -> Result<AudioEnhanceResult> {
    check_text("job_id", &req.job_id).map_err(|e| PipelineError::Separation(e.to_string()))?;
    check_sha256(&req.source_sha256)?;
    check_text("model_id", &req.model_id).map_err(|e| PipelineError::Separation(e.to_string()))?;
    check_text("model_version", &req.model_version).map_err(|e| PipelineError::Separation(e.to_string()))?;
    if req.denoise_level > 100 || req.dereverb_level > 100 || req.dialogue_enhance_level > 100 {
        return Err(PipelineError::Separation("enhance levels must be 0..=100".into()));
    }
    let output_sha256 = sha256_hex(
        format!(
            "mock-denoise-v1\nsource={}\ndenoise={}\ndereverb={}\ndialogue={}\n",
            req.source_sha256, req.denoise_level, req.dereverb_level, req.dialogue_enhance_level
        )
        .as_bytes(),
    );
    let provenance = provenance_row(
        &req.job_id,
        &req.source_sha256,
        &output_sha256,
        &req.model_id,
        &req.model_version,
        json!({
            "capability": "denoise",
            "denoise_level": req.denoise_level,
            "dereverb_level": req.dereverb_level,
            "dialogue_enhance_level": req.dialogue_enhance_level,
        }),
        created_at,
    )?;
    Ok(AudioEnhanceResult { output_sha256, provenance, worker_isolated: WORKER_ISOLATED_OFFLINE, network_used: false })
}

fn provenance_row(
    job_id: &str,
    source_sha256: &str,
    output_sha256: &str,
    model_id: &str,
    model_version: &str,
    params_json: serde_json::Value,
    created_at: DateTime<Utc>,
) -> Result<AudioJobProvenance> {
    let created_at_unix = u64::try_from(created_at.timestamp().max(0)).unwrap_or(0);
    let provenance = AudioJobProvenance {
        job_id: job_id.to_owned(),
        source_sha256: source_sha256.to_owned(),
        output_sha256: output_sha256.to_owned(),
        model_id: model_id.to_owned(),
        model_version: model_version.to_owned(),
        runtime_version: "audio-worker-mock".into(),
        backend: "offline".into(),
        params_json,
        sample_rate: 48_000,
        channels: 1,
        created_at_unix,
        consent_id: None,
        audit_hash: None,
    };
    provenance.validate().map_err(|e| PipelineError::Provenance(e.to_string()))?;
    Ok(provenance)
}
