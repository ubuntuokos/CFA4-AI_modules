//! Forced alignment onto [`Tick`] word and line spans (`cfa4-ai-align`).

use cfa4_ai_align::ctc::align_words;
use cfa4_ai_align::lines::{Options, Proposal, build, line_starts};
use cfa4_ai_align::normalize::normalize;
use cfa4_ai_align::vocab::Vocab;
use cfa4_time::Tick;
use serde_json::Value;

use crate::error::{PipelineError, Result};
use crate::segment::{SegmentKind, SpeechSegment, samples_to_tick};

/// CTC forced alignment. The emission is the model's log-probability matrix (20 ms frames).
pub fn align_ctc(text: &str, emission: &[f32], origin: Tick) -> Result<Proposal> {
    let vocab = Vocab::wav2vec2_960h();
    let norm = normalize(text, &vocab).map_err(|e| PipelineError::Align(e.to_string()))?;
    let frames = align_words(emission, &vocab, &norm).map_err(|e| PipelineError::Align(e.to_string()))?;
    let starts = line_starts(text);
    Ok(build(&norm, &frames, &starts, origin, &Options::default()))
}

/// Worker align JSON (`words[].start_sample/end_sample`) to Tick segments.
pub fn segments_from_worker_words(json: &Value, sample_rate: u32, language: &str, source_sha256: &str, provenance_id: &str) -> Result<Vec<SpeechSegment>> {
    let words = json.get("words").and_then(|v| v.as_array()).ok_or(PipelineError::Invalid("align result has no words"))?;
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let text = w.get("word").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let start = w.get("start_sample").and_then(|v| v.as_i64()).unwrap_or(0);
        let end = w.get("end_sample").and_then(|v| v.as_i64()).unwrap_or(start);
        if end <= start {
            continue;
        }
        out.push(SpeechSegment {
            id: format!("align-word-{i}"),
            kind: SegmentKind::AlignWord,
            start_tick: samples_to_tick(start, sample_rate)?.0,
            end_tick: samples_to_tick(end, sample_rate)?.0,
            language: language.to_owned(),
            text,
            source_sha256: source_sha256.to_owned(),
            provenance_id: provenance_id.to_owned(),
        });
    }
    Ok(out)
}

/// Proposal lines as MI segments.
pub fn segments_from_proposal(proposal: &Proposal, language: &str, source_sha256: &str, provenance_id: &str) -> Vec<SpeechSegment> {
    let mut out = Vec::new();
    for (i, w) in proposal.words.iter().enumerate() {
        if w.end.0 <= w.start.0 {
            continue;
        }
        out.push(SpeechSegment {
            id: format!("align-word-{i}"),
            kind: SegmentKind::AlignWord,
            start_tick: w.start.0,
            end_tick: w.end.0,
            language: language.to_owned(),
            text: w.text.clone(),
            source_sha256: source_sha256.to_owned(),
            provenance_id: provenance_id.to_owned(),
        });
    }
    for (i, line) in proposal.lines.iter().enumerate() {
        if line.end.0 <= line.start.0 {
            continue;
        }
        out.push(SpeechSegment {
            id: format!("align-line-{i}"),
            kind: SegmentKind::AlignLine,
            start_tick: line.start.0,
            end_tick: line.end.0,
            language: language.to_owned(),
            text: line.text.clone(),
            source_sha256: source_sha256.to_owned(),
            provenance_id: provenance_id.to_owned(),
        });
    }
    out
}
