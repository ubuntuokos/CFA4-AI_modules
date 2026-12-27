//! Silero VAD on the existing `cfa4-speech` tract path (K3). Never downloads.

use std::path::Path;

use async_trait::async_trait;
use cfa4_speech::vad::silero::{SileroVad, WINDOW};

use crate::error::{PipelineError, Result};

/// One speech interval in samples at 16 kHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VadSpan {
    pub start_sample: i64,
    pub end_sample: i64,
}

/// Silero VAD engine. Production uses tract; tests inject a mock. Not the audio.cpp worker.
#[async_trait]
pub trait SileroVadEngine: Send + Sync {
    /// Speech intervals of `pcm`. The weight file must already be on disk.
    async fn detect(&self, model_path: &Path, pcm: &[f32], sample_rate: u32, channels: u16) -> Result<Vec<VadSpan>>;
}

/// Existing tract Silero path (`cfa4-speech`, feature `silero`).
pub struct TractSilero;

fn to_mono_16k(pcm: &[f32], sample_rate: u32, channels: u16) -> Result<Vec<f32>> {
    if sample_rate != 16_000 {
        return Err(PipelineError::Invalid("Silero VAD tract path needs 16 kHz PCM"));
    }
    if channels == 0 {
        return Err(PipelineError::Invalid("channels is zero"));
    }
    if channels == 1 {
        return Ok(pcm.to_vec());
    }
    let ch = usize::from(channels);
    let frames = pcm.len() / ch;
    let mut mono = Vec::with_capacity(frames);
    for i in 0..frames {
        let mut sum = 0.0f32;
        for c in 0..ch {
            if let Some(v) = pcm.get(i.saturating_mul(ch).saturating_add(c)) {
                sum += *v;
            }
        }
        mono.push(sum / f32::from(channels));
    }
    Ok(mono)
}

fn spans_from_voiced(flags: &[bool]) -> Vec<VadSpan> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, &on) in flags.iter().enumerate() {
        match (start, on) {
            (None, true) => start = Some(i),
            (Some(s), false) => {
                push_span(&mut out, s, i);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        push_span(&mut out, s, flags.len());
    }
    out
}

fn push_span(out: &mut Vec<VadSpan>, start_win: usize, end_win: usize) {
    let start_sample = i64::try_from(start_win.saturating_mul(WINDOW)).unwrap_or(0);
    let end_sample = i64::try_from(end_win.saturating_mul(WINDOW)).unwrap_or(0);
    if end_sample > start_sample {
        out.push(VadSpan { start_sample, end_sample });
    }
}

#[async_trait]
impl SileroVadEngine for TractSilero {
    async fn detect(&self, model_path: &Path, pcm: &[f32], sample_rate: u32, channels: u16) -> Result<Vec<VadSpan>> {
        let mono = to_mono_16k(pcm, sample_rate, channels)?;
        let path = model_path.to_path_buf();
        let flags = tokio::task::spawn_blocking(move || {
            let vad = SileroVad::load_file(&path).map_err(|e| PipelineError::Runtime(e.to_string()))?;
            vad.voiced(&mono).map_err(|e| PipelineError::Runtime(e.to_string()))
        })
        .await
        .map_err(|e| PipelineError::Runtime(e.to_string()))??;
        Ok(spans_from_voiced(&flags))
    }
}
