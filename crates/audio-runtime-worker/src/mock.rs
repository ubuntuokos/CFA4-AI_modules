//! Deterministic mock backend: no model file contents, no network, no native library.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum MockError {
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Invalid(String),
}

pub fn run_mock(
    task: &str,
    text: Option<&str>,
    language: Option<&str>,
    pcm_in: Option<&[f32]>,
    sample_rate: u32,
    channels: u16,
    cancel: &AtomicBool,
    delay_ms: u64,
) -> Result<(Vec<f32>, Option<String>, Option<serde_json::Value>), MockError> {
    let steps = delay_ms.div_ceil(10).max(1);
    for _ in 0..steps {
        if cancel.load(Ordering::SeqCst) {
            return Err(MockError::Cancelled);
        }
        if delay_ms > 0 {
            thread::sleep(Duration::from_millis(10));
        }
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(MockError::Cancelled);
    }
    match task {
        "tts" | "vdes" | "gen" => {
            let prompt = text.unwrap_or("");
            if prompt.is_empty() {
                return Err(MockError::Invalid("tts needs text".into()));
            }
            let frames = sample_rate / 4; // 250 ms
            let mut pcm = Vec::with_capacity((frames * u32::from(channels)) as usize);
            for i in 0..frames {
                let t = i as f32 / sample_rate as f32;
                let s = (t * 440.0 * std::f32::consts::TAU).sin() * 0.1;
                for _ in 0..channels {
                    pcm.push(s);
                }
            }
            Ok((pcm, Some(format!("mock:{task}:{prompt}")), None))
        }
        "vad" => {
            let pcm = pcm_in.ok_or_else(|| MockError::Invalid("vad needs audio".into()))?;
            let energy = if pcm.is_empty() { 0.0 } else { pcm.iter().map(|s| s.abs()).sum::<f32>() / pcm.len() as f32 };
            let voiced = energy > 0.01;
            let frames = frame_count(pcm, channels);
            let segments = if voiced { serde_json::json!([{ "start_sample": 0, "end_sample": frames }]) } else { serde_json::json!([]) };
            Ok((Vec::new(), None, Some(serde_json::json!({ "voiced": voiced, "energy": energy, "sample_rate": sample_rate, "segments": segments }))))
        }
        "asr" => {
            let pcm = pcm_in.ok_or_else(|| MockError::Invalid("asr needs audio".into()))?;
            let frames = frame_count(pcm, channels);
            let forced = language.filter(|s| !s.is_empty());
            let detected = forced.unwrap_or("en");
            let transcript = "mock transcript";
            Ok((
                Vec::new(),
                Some(transcript.into()),
                Some(serde_json::json!({
                    "language": detected,
                    "language_forced": forced.is_some(),
                    "segments": [{ "text": transcript, "start_sample": 0, "end_sample": frames }],
                })),
            ))
        }
        "align" => {
            let pcm = pcm_in.ok_or_else(|| MockError::Invalid("align needs audio".into()))?;
            let frames = frame_count(pcm, channels);
            Ok((
                Vec::new(),
                text.map(str::to_string),
                Some(serde_json::json!({ "words": [{ "word": text.unwrap_or("mock"), "start_sample": 0, "end_sample": frames }] })),
            ))
        }
        other => Err(MockError::Invalid(format!("unsupported mock task {other}"))),
    }
}

fn frame_count(pcm: &[f32], channels: u16) -> usize {
    if channels == 0 { 0 } else { pcm.len() / usize::from(channels) }
}
