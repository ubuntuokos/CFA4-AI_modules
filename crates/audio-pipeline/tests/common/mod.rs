//! Shared P0 test doubles: RoutePort, mock Piper worker client, mock tract Silero.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use async_trait::async_trait;
use cfa4_ai_jobs::AiJobsError;
use cfa4_ai_jobs::prepare::{RouteChoice, RoutePort};
use cfa4_ai_models::{P0_KOKORO_ID, P0_PIPER_HU_ID, P0_SILERO_ID, P0_WHISPER_ID};
use cfa4_audio_pipeline::piper::{PiperAudio, PiperSynth};
use cfa4_audio_pipeline::vad::{SileroVadEngine, VadSpan};
use cfa4_audio_pipeline::{ModelRef, PipelineError};
use tokio_util::sync::CancellationToken;

pub struct P0Route;

fn choice(id: &str) -> RouteChoice {
    RouteChoice { implementation: id.into(), would_run: true, reason: "p0 test route".into() }
}

#[async_trait]
impl RoutePort for P0Route {
    async fn explain(&self, capability: &str) -> Result<Vec<RouteChoice>, AiJobsError> {
        if capability == "audio.tts" || capability == "AU-010" {
            return Ok(vec![choice(P0_PIPER_HU_ID), choice(P0_KOKORO_ID)]);
        }
        let id = match capability {
            "audio.vad" => P0_SILERO_ID,
            "audio.asr" => P0_WHISPER_ID,
            "sfx_gen" => "foley/mock",
            _ => P0_KOKORO_ID,
        };
        Ok(vec![choice(id)])
    }
}

/// English TTS: RoutePort names Kokoro.
pub struct EnTtsRoute;

#[async_trait]
impl RoutePort for EnTtsRoute {
    async fn explain(&self, capability: &str) -> Result<Vec<RouteChoice>, AiJobsError> {
        if capability == "audio.tts" || capability == "AU-010" {
            return Ok(vec![choice(P0_KOKORO_ID)]);
        }
        P0Route.explain(capability).await
    }
}

pub struct MockPiper {
    pub calls: Mutex<u32>,
}

impl MockPiper {
    pub fn new() -> Self {
        Self { calls: Mutex::new(0) }
    }
}

#[async_trait]
impl PiperSynth for MockPiper {
    async fn speak(&self, _job_id: &str, _model: &ModelRef, text: &str, _cancel: CancellationToken) -> Result<PiperAudio, PipelineError> {
        *self.calls.lock().unwrap() += 1;
        if text.trim().is_empty() {
            return Err(PipelineError::Invalid("tts text is empty"));
        }
        Ok(PiperAudio { pcm: vec![0.1; 2_205], sample_rate: 22_050 })
    }
}

pub struct MockSilero;

#[async_trait]
impl SileroVadEngine for MockSilero {
    async fn detect(&self, model_path: &Path, pcm: &[f32], sample_rate: u32, _channels: u16) -> Result<Vec<VadSpan>, PipelineError> {
        if !model_path.is_file() {
            return Err(PipelineError::ModelMissing(model_path.display().to_string()));
        }
        if sample_rate == 0 {
            return Err(PipelineError::Invalid("sample_rate is zero"));
        }
        let end = i64::try_from(pcm.len().min(8_000)).unwrap_or(0);
        Ok(vec![VadSpan { start_sample: 0, end_sample: end.max(1) }])
    }
}

pub struct KokoroHuRoute;

#[async_trait]
impl RoutePort for KokoroHuRoute {
    async fn explain(&self, _capability: &str) -> Result<Vec<RouteChoice>, AiJobsError> {
        Ok(vec![choice(P0_KOKORO_ID)])
    }
}

#[allow(dead_code)]
pub fn empty_map() -> BTreeMap<String, String> {
    BTreeMap::new()
}
