//! MI-indexable speech segments. Every timestamp is [`cfa4_time::Tick`] (AC-05, AC-24).

use cfa4_mi::{Provenance, TimeAnchor};
use cfa4_time::Tick;
use serde::{Deserialize, Serialize};

use crate::error::{PipelineError, Result};

/// Kind of one exported segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    Asr,
    Vad,
    AlignWord,
    AlignLine,
    Tts,
}

/// One Media Intelligence segment. Times are ticks, never `f64` seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechSegment {
    pub id: String,
    pub kind: SegmentKind,
    pub start_tick: i64,
    pub end_tick: i64,
    pub language: String,
    pub text: String,
    pub source_sha256: String,
    pub provenance_id: String,
}

impl SpeechSegment {
    pub fn start(&self) -> Tick {
        Tick(self.start_tick)
    }

    pub fn end(&self) -> Tick {
        Tick(self.end_tick)
    }

    /// Half-open MI anchor. Empty or inverted ranges are refused.
    pub fn anchor(&self) -> Result<TimeAnchor> {
        TimeAnchor::new(self.start(), self.end()).map_err(|e| PipelineError::Invalid(e_static(e)))
    }
}

fn e_static(err: cfa4_mi::MiError) -> &'static str {
    match err {
        cfa4_mi::MiError::InvalidAnchor(s) => s,
        _ => "invalid media intelligence anchor",
    }
}

/// Payload the `cfa4-mi` / pgvector indexer can consume. No database schema lives here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MiPayload {
    pub schema: String,
    pub source_sha256: String,
    pub provenance_id: String,
    pub provenance: Provenance,
    pub language: String,
    pub segments: Vec<SpeechSegment>,
}

impl MiPayload {
    pub const SCHEMA: &'static str = "cfa4.mi.audio.segments.v1";

    pub fn new(source_sha256: String, provenance_id: String, language: String, provenance: Provenance, segments: Vec<SpeechSegment>) -> Self {
        Self { schema: Self::SCHEMA.into(), source_sha256, provenance_id, language, provenance, segments }
    }
}

/// Converts a sample index to ticks at `sample_rate`. A zero rate is refused.
pub fn samples_to_tick(sample: i64, sample_rate: u32) -> Result<Tick> {
    if sample_rate == 0 {
        return Err(PipelineError::Invalid("sample_rate is zero"));
    }
    if sample < 0 {
        return Err(PipelineError::Invalid("sample index is negative"));
    }
    Ok(Tick::from_units(sample, i64::from(sample_rate)))
}

/// Duration of interleaved PCM as ticks.
pub fn pcm_duration_ticks(pcm_len: usize, channels: u16, sample_rate: u32) -> Result<Tick> {
    if channels == 0 {
        return Err(PipelineError::Invalid("channels is zero"));
    }
    let frames = pcm_len / usize::from(channels);
    let frames_i = i64::try_from(frames).map_err(|_| PipelineError::Invalid("pcm is too long"))?;
    samples_to_tick(frames_i, sample_rate)
}
