// SPDX-License-Identifier: GPL-3.0-or-later
//! The speech worker core (AI-MOVE-2a, `docs/plans/CFA4-AI-MODULES-ATHELYEZES-001`).
//!
//! [`Worker::handle`] takes one host message of the CFA4 AI worker protocol (v3, the `cfa4-sdk`
//! crate `cfa4-ai-protocol`) and returns the worker's replies. Audio comes in and the transcript
//! goes out through the [`BufferIo`] trait, so this crate has no shared-memory mapping (that needs
//! `unsafe`, which only `crates/platform` may hold, R2.3) and no process loop: both are the next
//! slice. Models are brought in through [`Loader`]; this crate never downloads anything.
//!
//! Contract of the one implementation, [`IMPL_TRANSCRIBE`]: input `audio` (kind `audio`, format
//! `pcm-f32`, mono, 16 kHz), output `transcript` (kind `json`, format `utf8-json`; the
//! `cfa4_project::Transcript` as JSON). Optional params: `language` (ISO 639-1 string).
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use cfa4_ai_protocol::{
    Buffer, BufferKind, Caps, Device, ErrorCode, ErrorMessage, Hello, Limits, Load, Loaded, MAX_BUFFER_LEN, Message, PROTOCOL_VERSION, PixelFormat, Run,
    RunResult, Stats, WorkerInfo,
};
use cfa4_speech::{Options, SAMPLE_RATE, SpeechError, Transcriber};

/// The one implementation id this worker offers.
pub const IMPL_TRANSCRIBE: &str = "whisper-transcribe";

/// Largest audio input accepted, in bytes (about 2 h of 16 kHz mono f32). Hostile sizes are refused
/// before anything is allocated (R2.4).
pub const MAX_AUDIO_BYTES: u64 = 2 * 3600 * SAMPLE_RATE as u64 * 4;

/// Access to the buffers of a run. The host's shared-memory segments are behind this trait.
pub trait BufferIo {
    /// The bytes of `buffer` (already bounds-checked against `MAX_AUDIO_BYTES` by the caller).
    fn read(&self, buffer: &Buffer) -> Result<Vec<u8>, String>;
    /// Writes `bytes` at the start of `buffer`; the caller made sure they fit `buffer.len`.
    fn write(&mut self, buffer: &Buffer, bytes: &[u8]) -> Result<(), String>;
}

/// Brings a transcriber into memory (a model the user already downloaded and accepted).
pub trait Loader {
    /// Loads the model of `implementation` from `weights_dir` (`None` = the default model dir).
    fn load(&mut self, implementation: &str, weights_dir: Option<&str>) -> Result<Box<dyn Transcriber>, SpeechError>;
}

/// The worker state: whether the host said hello, and the loaded transcriber.
pub struct Worker<I: BufferIo, L: Loader> {
    io: I,
    loader: L,
    version: String,
    next_id: u64,
    hello_seen: bool,
    loaded: Option<(Device, Box<dyn Transcriber>)>,
}

impl<I: BufferIo, L: Loader> Worker<I, L> {
    pub fn new(io: I, loader: L, version: &str) -> Self {
        Self { io, loader, version: version.to_string(), next_id: 0, hello_seen: false, loaded: None }
    }

    fn id(&mut self) -> u64 {
        self.next_id = self.next_id.saturating_add(1);
        self.next_id
    }

    /// The worker's reply to `message`. `shutdown` returns no reply (the caller ends its loop).
    pub fn handle(&mut self, message: Message) -> Vec<Message> {
        match message {
            Message::Hello(h) => self.hello(h),
            Message::Load(l) => self.load(l),
            Message::Run(r) => self.run(r),
            Message::Unload(u) => {
                if u.implementation == IMPL_TRANSCRIBE && self.loaded.as_ref().is_some_and(|(d, _)| u.device.is_none_or(|x| x == *d)) {
                    self.loaded = None;
                }
                let loaded = Vec::new();
                let reply = self.id();
                vec![Message::Stats(Stats { id: reply, reply_to: Some(u.id), loaded, rss_mb: None })]
            }
            Message::Cancel(c) => {
                // The transcription runs to completion inside `handle`, so a cancel can only arrive
                // after the result: nothing is running to stop.
                let _ = c;
                Vec::new()
            }
            Message::Shutdown(_) => Vec::new(),
            other => vec![self.error(Some(other.id()), None, ErrorCode::Protocol, format!("unexpected `{}` message", other.kind()))],
        }
    }

    fn hello(&mut self, h: Hello) -> Vec<Message> {
        let id = self.id();
        match cfa4_ai_protocol::negotiate(h.protocol, cfa4_ai_protocol::MIN_PROTOCOL_VERSION, PROTOCOL_VERSION) {
            None => vec![self.error(Some(h.id), None, ErrorCode::Protocol, "no common protocol version".into())],
            Some(protocol) => {
                self.hello_seen = true;
                vec![Message::Caps(Caps {
                    id,
                    reply_to: h.id,
                    protocol,
                    worker: WorkerInfo { name: "cfa4-speech-worker".into(), version: self.version.clone(), license: Some("GPL-3.0-or-later".into()) },
                    impls: vec![IMPL_TRANSCRIBE.into()],
                    limits: Limits { max_jobs: 1, max_buffer_bytes: Some(MAX_AUDIO_BYTES) },
                    devices: Some(vec![Device::Cpu]),
                    features: None,
                })]
            }
        }
    }

    fn load(&mut self, l: Load) -> Vec<Message> {
        if !self.hello_seen {
            return vec![self.error(Some(l.id), None, ErrorCode::Protocol, "load before hello".into())];
        }
        if l.implementation != IMPL_TRANSCRIBE {
            return vec![self.error(Some(l.id), None, ErrorCode::Unsupported, format!("unknown implementation `{}`", l.implementation))];
        }
        if l.device != Device::Cpu {
            return vec![self.error(Some(l.id), None, ErrorCode::Unsupported, "this worker runs on the CPU only".into())];
        }
        let loaded = catch_unwind(AssertUnwindSafe(|| self.loader.load(&l.implementation, l.weights_dir.as_deref())));
        match loaded {
            Ok(Ok(t)) => {
                self.loaded = Some((l.device, t));
                let id = self.id();
                vec![Message::Loaded(Loaded { id, reply_to: l.id, implementation: l.implementation, vram_mb: 0 })]
            }
            Ok(Err(e)) => vec![self.error(Some(l.id), None, speech_code(&e), e.to_string())],
            Err(_) => vec![self.error(Some(l.id), None, ErrorCode::Crash, "the model loader panicked".into())],
        }
    }

    fn run(&mut self, r: Run) -> Vec<Message> {
        let job = Some(r.job.clone());
        match self.run_inner(&r) {
            Ok(outputs) => {
                let id = self.id();
                vec![Message::Result(RunResult { id, reply_to: r.id, job: r.job, outputs, metrics: None, watermarked: None })]
            }
            Err((code, text)) => vec![self.error(Some(r.id), job, code, text)],
        }
    }

    fn run_inner(&mut self, r: &Run) -> Result<BTreeMap<String, Buffer>, (ErrorCode, String)> {
        let bad = |t: &str| (ErrorCode::InvalidInput, t.to_string());
        if r.implementation != IMPL_TRANSCRIBE {
            return Err((ErrorCode::Unsupported, format!("unknown implementation `{}`", r.implementation)));
        }
        let Some((_, transcriber)) = self.loaded.as_ref() else {
            return Err((ErrorCode::ModelMissing, "the model is not loaded".into()));
        };
        let input = r.inputs.get("audio").ok_or_else(|| bad("missing input `audio`"))?;
        let output = r.outputs.get("transcript").ok_or_else(|| bad("missing output `transcript`"))?;
        if input.kind != BufferKind::Audio || input.format != Some(PixelFormat::PcmF32) {
            return Err(bad("`audio` must be kind audio, format pcm-f32"));
        }
        if output.kind != BufferKind::Json {
            return Err(bad("`transcript` must be kind json"));
        }
        if input.len == 0 || input.len % 4 != 0 || input.len > MAX_AUDIO_BYTES || input.len > MAX_BUFFER_LEN {
            return Err(bad("`audio` length is zero, not a whole number of f32 samples, or too large"));
        }
        let bytes = self.io.read(input).map_err(|e| (ErrorCode::InvalidInput, e))?;
        if bytes.len() as u64 != input.len {
            return Err(bad("the audio buffer is shorter than it says"));
        }
        let samples: Vec<f32> = bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let language = match r.params.get("language") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(s)) if (2..=3).contains(&s.len()) && s.chars().all(|c| c.is_ascii_lowercase()) => Some(s.clone()),
            Some(_) => return Err(bad("`language` must be a two or three letter lowercase code")),
        };
        let options = Options { language, ..Options::default() };
        let done = catch_unwind(AssertUnwindSafe(|| transcriber.transcribe(&samples, &options, &mut |_, _| true)));
        let transcript = match done {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => return Err((speech_code(&e), e.to_string())),
            Err(_) => return Err((ErrorCode::Crash, "the transcriber panicked".into())),
        };
        let json = serde_json::to_vec(&transcript).map_err(|e| (ErrorCode::ModelError, e.to_string()))?;
        if json.len() as u64 > output.len {
            return Err((ErrorCode::Oom, format!("the transcript needs {} bytes, the output buffer has {}", json.len(), output.len)));
        }
        self.io.write(output, &json).map_err(|e| (ErrorCode::InvalidInput, e))?;
        let mut written = output.clone();
        written.len = json.len() as u64;
        written.format = Some(PixelFormat::Utf8Json);
        Ok(BTreeMap::from([("transcript".to_string(), written)]))
    }

    fn error(&mut self, reply_to: Option<u64>, job: Option<String>, code: ErrorCode, message: String) -> Message {
        let id = self.id();
        Message::Error(ErrorMessage { id, reply_to, job, code, message, retryable: Some(false) })
    }
}

fn speech_code(e: &SpeechError) -> ErrorCode {
    match e {
        SpeechError::Cancelled => ErrorCode::Cancelled,
        SpeechError::NotInstalled(_) => ErrorCode::ModelMissing,
        SpeechError::UnknownModel(_) | SpeechError::Unavailable(_) => ErrorCode::Unsupported,
        SpeechError::Model(_) | SpeechError::Download(_) | SpeechError::Io(_) => ErrorCode::ModelError,
    }
}

#[cfg(test)]
mod tests;
