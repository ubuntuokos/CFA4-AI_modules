//! Multi-track Voice Studio session, Voice Design, Captures and conlang takes (AC-16, AC-17, AC-23).
//!
//! Original takes are never overwritten. Every media timestamp is [`Tick`]. Captures store
//! metadata only: no sample is bundled and nothing is downloaded (R4.7). Voice Design describes
//! a synthetic character and does not clone a real person.

use cfa4_ai_jobs::AudioJobProvenance;
use cfa4_conlang::{ConlangSynthesisRequest, ConlangUtterancePlan, mock_synthesize, validate_plan};
use cfa4_time::Tick;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{PipelineError, Result};
use crate::hash::sha256_hex;
use crate::lang::language_row;

/// Longest identifier or label.
pub const MAX_TEXT: usize = 256;
/// Longest Voice Design timbre description.
pub const MAX_TIMBRE: usize = 1024;
/// Speaking-rate milli units: 1000 = the default rate.
pub const SPEAKING_RATE_MIN: u32 = 250;
/// Upper speaking-rate bound.
pub const SPEAKING_RATE_MAX: u32 = 4_000;
/// Pitch offset bound in whole semitones.
pub const PITCH_SEMITONES_MAX: i32 = 24;
/// Energy bound in whole dB.
pub const ENERGY_DB_MIN: i32 = -60;
/// Upper energy bound in whole dB.
pub const ENERGY_DB_MAX: i32 = 12;

/// What produced a take. The original media is never replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TakeOrigin {
    Recorded,
    Tts,
    VoiceDesign,
    Capture,
    Conlang,
}

/// One versioned, timeline-placeable take. Times are [`Tick`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceTake {
    pub take_id: String,
    pub take_version: u32,
    pub start_tick: Tick,
    pub duration_tick: Tick,
    pub source_sha256: String,
    pub output_sha256: String,
    pub origin: TakeOrigin,
    pub provenance: AudioJobProvenance,
}

impl VoiceTake {
    /// End tick of this take on the timeline. Overflow is refused.
    pub fn end_tick(&self) -> Result<Tick> {
        let end = self.start_tick.0.checked_add(self.duration_tick.0).ok_or(PipelineError::Invalid("take end tick overflow"))?;
        Ok(Tick(end))
    }

    fn validate(&self) -> Result<()> {
        check_text("take_id", &self.take_id)?;
        if self.take_version == 0 {
            return Err(PipelineError::VoiceStudio("take_version must be >= 1".into()));
        }
        if self.duration_tick.0 <= 0 {
            return Err(PipelineError::VoiceStudio("duration_tick must be positive".into()));
        }
        check_sha256(&self.source_sha256)?;
        check_sha256(&self.output_sha256)?;
        self.provenance.validate().map_err(|e| PipelineError::Provenance(e.to_string()))?;
        let _ = self.end_tick()?;
        Ok(())
    }
}

/// One history row: a take was added or the active take changed. Prior takes stay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceStudioEvent {
    TakeAdded { track_id: String, take_id: String, take_version: u32 },
    ActiveTakeChanged { track_id: String, from_take_id: Option<String>, to_take_id: String },
}

/// One narration or dialogue track. Takes are append-only (AC-16).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceTrack {
    pub track_id: String,
    pub label: String,
    takes: Vec<VoiceTake>,
    pub active_take: Option<String>,
    history: Vec<VoiceStudioEvent>,
}

impl VoiceTrack {
    /// Empty track.
    pub fn new(track_id: impl Into<String>, label: impl Into<String>) -> Result<Self> {
        let track_id = track_id.into();
        let label = label.into();
        check_text("track_id", &track_id)?;
        check_text("label", &label)?;
        Ok(Self { track_id, label, takes: Vec::new(), active_take: None, history: Vec::new() })
    }

    /// Append-only take list. Earlier versions stay readable.
    pub fn takes(&self) -> &[VoiceTake] {
        &self.takes
    }

    /// Full add/switch history.
    pub fn history(&self) -> &[VoiceStudioEvent] {
        &self.history
    }

    /// The take currently selected for playback, if any.
    pub fn active(&self) -> Option<&VoiceTake> {
        let id = self.active_take.as_deref()?;
        self.takes.iter().find(|t| t.take_id == id)
    }

    /// Looks up a take by id without mutating it.
    pub fn take(&self, take_id: &str) -> Option<&VoiceTake> {
        self.takes.iter().find(|t| t.take_id == take_id)
    }

    fn next_version(&self) -> Result<u32> {
        let last = self.takes.last().map(|t| t.take_version).unwrap_or(0);
        last.checked_add(1).ok_or(PipelineError::VoiceStudio("take_version overflow".into()))
    }
}

/// Synthetic voice-character description. Works without cloning a real person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceDesignSpec {
    pub id: String,
    pub label: String,
    pub language_code: String,
    pub timbre_description: String,
    /// Milli units: 1000 = default speaking rate.
    pub speaking_rate: u32,
    pub pitch_semitones: i32,
    pub energy_db: i32,
}

impl VoiceDesignSpec {
    /// Always synthetic: Voice Design does not bind a real speaker.
    pub fn is_synthetic(&self) -> bool {
        true
    }

    /// Checks the 35-code matrix and the integer ranges. Hostile input is an error.
    pub fn validate(&self) -> Result<()> {
        check_text("id", &self.id)?;
        check_text("label", &self.label)?;
        if language_row(&self.language_code).is_none() {
            return Err(PipelineError::LanguageUnsupported(self.language_code.clone()));
        }
        let timbre = self.timbre_description.trim();
        if timbre.is_empty() || timbre.chars().count() > MAX_TIMBRE || timbre.chars().any(char::is_control) {
            return Err(PipelineError::VoiceStudio("timbre_description is empty, too long or has control characters".into()));
        }
        if !(SPEAKING_RATE_MIN..=SPEAKING_RATE_MAX).contains(&self.speaking_rate) {
            return Err(PipelineError::VoiceStudio("speaking_rate is out of range".into()));
        }
        if self.pitch_semitones < -PITCH_SEMITONES_MAX || self.pitch_semitones > PITCH_SEMITONES_MAX {
            return Err(PipelineError::VoiceStudio("pitch_semitones is out of range".into()));
        }
        if !(ENERGY_DB_MIN..=ENERGY_DB_MAX).contains(&self.energy_db) {
            return Err(PipelineError::VoiceStudio("energy_db is out of range".into()));
        }
        Ok(())
    }
}

/// Reference-sample descriptor. The crate stores metadata only (R4.7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceCapture {
    pub capture_id: String,
    pub label: String,
    pub sha256: String,
    pub duration_tick: Tick,
    pub sample_rate_hz: u32,
    pub language_code: String,
    pub snr_db_estimate: i32,
    pub qc_passed: bool,
}

impl VoiceCapture {
    /// Checks hashes, ticks, sample rate and the 35-code matrix. Does not open a file.
    pub fn validate(&self) -> Result<()> {
        check_text("capture_id", &self.capture_id)?;
        check_text("label", &self.label)?;
        check_sha256(&self.sha256)?;
        if self.duration_tick.0 <= 0 {
            return Err(PipelineError::VoiceStudio("capture duration_tick must be positive".into()));
        }
        if self.sample_rate_hz == 0 {
            return Err(PipelineError::Invalid("sample_rate_hz is zero"));
        }
        if language_row(&self.language_code).is_none() {
            return Err(PipelineError::LanguageUnsupported(self.language_code.clone()));
        }
        Ok(())
    }
}

/// Captures never download a model or a sample (R4.7).
pub fn refuse_capture_download() -> Result<()> {
    Err(PipelineError::AutoDownloadRefused)
}

/// Non-destructive multi-track narration / dubbing session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceStudioSession {
    pub session_id: String,
    tracks: Vec<VoiceTrack>,
    captures: Vec<VoiceCapture>,
    designs: Vec<VoiceDesignSpec>,
}

impl VoiceStudioSession {
    /// Empty session.
    pub fn new(session_id: impl Into<String>) -> Result<Self> {
        let session_id = session_id.into();
        check_text("session_id", &session_id)?;
        Ok(Self { session_id, tracks: Vec::new(), captures: Vec::new(), designs: Vec::new() })
    }

    pub fn tracks(&self) -> &[VoiceTrack] {
        &self.tracks
    }

    pub fn captures(&self) -> &[VoiceCapture] {
        &self.captures
    }

    pub fn designs(&self) -> &[VoiceDesignSpec] {
        &self.designs
    }

    pub fn track(&self, track_id: &str) -> Option<&VoiceTrack> {
        self.tracks.iter().find(|t| t.track_id == track_id)
    }

    fn track_mut(&mut self, track_id: &str) -> Result<&mut VoiceTrack> {
        self.tracks.iter_mut().find(|t| t.track_id == track_id).ok_or_else(|| PipelineError::VoiceStudio(format!("unknown track `{track_id}`")))
    }

    /// Adds an empty track.
    pub fn add_track(&mut self, track_id: impl Into<String>, label: impl Into<String>) -> Result<()> {
        let track = VoiceTrack::new(track_id, label)?;
        if self.tracks.iter().any(|t| t.track_id == track.track_id) {
            return Err(PipelineError::VoiceStudio(format!("track `{}` already exists", track.track_id)));
        }
        self.tracks.push(track);
        Ok(())
    }

    /// Appends a new take. Existing takes, including the original, stay unchanged (AC-16).
    pub fn add_take(&mut self, track_id: &str, mut take: VoiceTake) -> Result<VoiceTake> {
        let track = self.track_mut(track_id)?;
        if track.takes.iter().any(|t| t.take_id == take.take_id) {
            return Err(PipelineError::VoiceStudio(format!("take `{}` already exists; original takes are never overwritten", take.take_id)));
        }
        let expected = track.next_version()?;
        if take.take_version == 0 {
            take.take_version = expected;
        }
        if take.take_version != expected {
            return Err(PipelineError::VoiceStudio(format!("take_version must be {expected}")));
        }
        take.validate()?;
        let take_id = take.take_id.clone();
        let version = take.take_version;
        let first = track.takes.is_empty();
        track.takes.push(take.clone());
        track.history.push(VoiceStudioEvent::TakeAdded { track_id: track.track_id.clone(), take_id: take_id.clone(), take_version: version });
        if first {
            track.active_take = Some(take_id.clone());
            track.history.push(VoiceStudioEvent::ActiveTakeChanged { track_id: track.track_id.clone(), from_take_id: None, to_take_id: take_id });
        }
        Ok(take)
    }

    /// Selects another existing take. The previous take stays in the list.
    pub fn set_active_take(&mut self, track_id: &str, take_id: &str) -> Result<()> {
        check_text("take_id", take_id)?;
        let track = self.track_mut(track_id)?;
        if !track.takes.iter().any(|t| t.take_id == take_id) {
            return Err(PipelineError::VoiceStudio(format!("unknown take `{take_id}`")));
        }
        let from = track.active_take.clone();
        if from.as_deref() == Some(take_id) {
            return Ok(());
        }
        track.active_take = Some(take_id.to_owned());
        track.history.push(VoiceStudioEvent::ActiveTakeChanged { track_id: track.track_id.clone(), from_take_id: from, to_take_id: take_id.to_owned() });
        Ok(())
    }

    /// Registers a validated Voice Design spec.
    pub fn add_design(&mut self, spec: VoiceDesignSpec) -> Result<()> {
        spec.validate()?;
        if self.designs.iter().any(|d| d.id == spec.id) {
            return Err(PipelineError::VoiceStudio(format!("design `{}` already exists", spec.id)));
        }
        self.designs.push(spec);
        Ok(())
    }

    /// Registers capture metadata. No file is copied or downloaded.
    pub fn add_capture(&mut self, capture: VoiceCapture) -> Result<()> {
        capture.validate()?;
        if self.captures.iter().any(|c| c.capture_id == capture.capture_id) {
            return Err(PipelineError::VoiceStudio(format!("capture `{}` already exists", capture.capture_id)));
        }
        self.captures.push(capture);
        Ok(())
    }
}

/// Places a conlang utterance on a track as a new [`VoiceTake`] with provenance (AC-17, AC-23).
///
/// Uses the offline [`mock_synthesize`] contract: no model download, no bundled weights.
pub fn schedule_conlang_utterance(
    session: &mut VoiceStudioSession,
    track_id: &str,
    take_id: &str,
    start_tick: Tick,
    plan: &ConlangUtterancePlan,
    request: &ConlangSynthesisRequest,
    created_at: DateTime<Utc>,
) -> Result<VoiceTake> {
    check_text("take_id", take_id)?;
    validate_plan(plan).map_err(|e| PipelineError::Conlang(e.to_string()))?;
    if request.plan != *plan {
        return Err(PipelineError::Conlang("synthesis request plan does not match the utterance plan".into()));
    }
    let mock = mock_synthesize(request).map_err(|e| PipelineError::Conlang(e.to_string()))?;
    if mock.duration.0 <= 0 {
        return Err(PipelineError::Conlang("conlang utterance duration is empty".into()));
    }
    let created_at_unix = u64::try_from(created_at.timestamp().max(0)).unwrap_or(0);
    let provenance = AudioJobProvenance {
        job_id: request.job_id.clone(),
        source_sha256: request.source_sha256.clone(),
        output_sha256: mock.output_sha256.clone(),
        model_id: request.model_id.clone(),
        model_version: request.model_version.clone(),
        runtime_version: "conlang-mock".into(),
        backend: "offline".into(),
        params_json: json!({
            "capability": request.task.capability_id(),
            "language_id": request.language_id,
            "sample_rate": request.sample_rate,
            "start_tick": start_tick.0,
            "duration_tick": mock.duration.0,
        }),
        sample_rate: mock.sample_rate,
        channels: mock.channels,
        created_at_unix,
        consent_id: None,
        audit_hash: None,
    };
    provenance.validate().map_err(|e| PipelineError::Provenance(e.to_string()))?;
    let take = VoiceTake {
        take_id: take_id.to_owned(),
        take_version: 0,
        start_tick,
        duration_tick: mock.duration,
        source_sha256: request.source_sha256.clone(),
        output_sha256: mock.output_sha256,
        origin: TakeOrigin::Conlang,
        provenance,
    };
    session.add_take(track_id, take)
}

/// Builds a recorded/TTS/design take with a deterministic mock output hash (no model).
pub fn mock_take(
    take_id: &str,
    start_tick: Tick,
    duration_tick: Tick,
    origin: TakeOrigin,
    job_id: &str,
    source_sha256: &str,
    created_at: DateTime<Utc>,
) -> Result<VoiceTake> {
    check_text("take_id", take_id)?;
    check_text("job_id", job_id)?;
    check_sha256(source_sha256)?;
    if duration_tick.0 <= 0 {
        return Err(PipelineError::VoiceStudio("duration_tick must be positive".into()));
    }
    let output_sha256 = sha256_hex(format!("mock-take-v1\ntake={take_id}\nsource={source_sha256}\nduration={}\n", duration_tick.0).as_bytes());
    let created_at_unix = u64::try_from(created_at.timestamp().max(0)).unwrap_or(0);
    let provenance = AudioJobProvenance {
        job_id: job_id.to_owned(),
        source_sha256: source_sha256.to_owned(),
        output_sha256: output_sha256.clone(),
        model_id: "voice-studio-mock".into(),
        model_version: "local".into(),
        runtime_version: "voice-studio".into(),
        backend: "offline".into(),
        params_json: json!({ "origin": origin_token(origin), "start_tick": start_tick.0, "duration_tick": duration_tick.0 }),
        sample_rate: 48_000,
        channels: 1,
        created_at_unix,
        consent_id: None,
        audit_hash: None,
    };
    Ok(VoiceTake {
        take_id: take_id.to_owned(),
        take_version: 0,
        start_tick,
        duration_tick,
        source_sha256: source_sha256.to_owned(),
        output_sha256,
        origin,
        provenance,
    })
}

fn origin_token(origin: TakeOrigin) -> &'static str {
    match origin {
        TakeOrigin::Recorded => "recorded",
        TakeOrigin::Tts => "tts",
        TakeOrigin::VoiceDesign => "voice_design",
        TakeOrigin::Capture => "capture",
        TakeOrigin::Conlang => "conlang",
    }
}

pub(crate) fn check_text(field: &'static str, value: &str) -> Result<()> {
    let t = value.trim();
    if t.is_empty() || t.chars().count() > MAX_TEXT || t.chars().any(char::is_control) {
        return Err(PipelineError::VoiceStudio(format!("{field} is empty, too long or has control characters")));
    }
    Ok(())
}

pub(crate) fn check_sha256(hex: &str) -> Result<()> {
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        Ok(())
    } else {
        Err(PipelineError::Provenance("need 64 lowercase hex characters".into()))
    }
}
