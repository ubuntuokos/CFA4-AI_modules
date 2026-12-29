//! SRT / WebVTT and MI JSON export of pipeline segments (AC-24). Times stay [`Tick`].

use cfa4_captions::{Cue, Document, Format, WriteOptions};
use serde_json::Value;

use crate::error::{PipelineError, Result};
use crate::segment::{MiPayload, SegmentKind, SpeechSegment};

/// Caption document from ASR or alignment lines. VAD-only rows are skipped (no text).
pub fn caption_document(segments: &[SpeechSegment]) -> Document {
    let mut cues = Vec::new();
    for seg in segments {
        if matches!(seg.kind, SegmentKind::Vad) {
            continue;
        }
        if seg.text.trim().is_empty() || seg.end_tick <= seg.start_tick {
            continue;
        }
        cues.push(Cue { start: seg.start(), end: seg.end(), text: seg.text.clone(), speaker: None, id: Some(seg.id.clone()), settings: String::new() });
    }
    let mut doc = Document { cues, blocks: Vec::new(), warnings: Vec::new(), language: None };
    doc.normalize();
    doc
}

/// SubRip bytes.
pub fn to_srt(segments: &[SpeechSegment]) -> Vec<u8> {
    cfa4_captions::write(&caption_document(segments), Format::Srt, WriteOptions::default())
}

/// WebVTT bytes.
pub fn to_webvtt(segments: &[SpeechSegment]) -> Vec<u8> {
    cfa4_captions::write(&caption_document(segments), Format::WebVtt, WriteOptions::default())
}

/// MI JSON payload. Tick fields are integers.
pub fn to_mi_json(payload: &MiPayload) -> Result<Value> {
    serde_json::to_value(payload).map_err(|e| PipelineError::Captions(e.to_string()))
}
