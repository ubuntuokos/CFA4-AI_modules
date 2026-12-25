//! Piper worker (NY-2b-2c): text to speech with Piper/VITS voices over the CFA4 AI worker
//! protocol v3 (`cfa4-sdk`, `docs/protocol.md`).
//!
//! * `impl` is `piper-<voice>` in the protocol's id alphabet (lower case, `_` written as `-`), e.g.
//!   `piper-hu-hu-anna-medium` for the voice file `hu_HU-anna-medium`; `load.weights_dir` is the
//!   user's models directory holding `<voice>.onnx` and `<voice>.onnx.json`. Nothing is downloaded here;
//!   a missing voice is `model_missing` (the host offers the download), never a fallback.
//! * `run.inputs.text`: a `json` buffer with `{"text": "...", "speaker": 0}` (`speaker` optional,
//!   multi-speaker voices only).
//! * `run.outputs.audio`: an `audio` `pcm-f32` buffer, mono, little endian; the worker writes the
//!   samples at its offset and returns it with `len` set to the bytes written (the segment is
//!   the maximum; too short a segment is `invalid_input`).
//! * `run.outputs.info`: a `json` buffer holding `{"sample_rate":22050,"samples":N}`.
//! * `run.params`, all optional: `speed` (0.5..=2.0, default 1.0; larger is faster) and the voice's
//!   own settings for this run (CFA4-HUMANIZER-001 H2): `length_scale` (0.5..=2.0; larger is slower,
//!   `speed` still divides it), `noise_scale` and `noise_w` (0.0..=2.0). A value outside its range
//!   is `invalid_input`, never clamped; an absent one keeps the value in the voice's `.onnx.json`.
//!
//! Single job at a time; `cancel` is not offered. A language without a text front end yet is
//! `unsupported`, never read with another language's rules.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Instant;

use cfa4_ai_protocol::{
    Buffer, BufferKind, Caps, Device, ErrorCode, ErrorMessage, Limits, Loaded, MIN_PROTOCOL_VERSION, Message, MessageReader, Metrics, PROTOCOL_VERSION,
    PixelFormat, ProtocolError, Residency, Run, RunResult, Stats, WorkerInfo, negotiate, validate, write_message,
};

#[cfg(feature = "ort")]
pub mod engine;

/// Where POSIX shared-memory segments appear on Linux.
pub const SHM_DIR: &str = "/dev/shm";
/// Largest text input accepted.
pub const MAX_TEXT_BYTES: u64 = 64 * 1024;
/// Largest audio the worker writes (about 10 minutes at 22.05 kHz).
pub const MAX_AUDIO_BYTES: u64 = 64 << 20;
/// `impl` prefix of every Piper voice.
pub const IMPL_PREFIX: &str = "piper-";

/// A synthesis failure, mapped to a protocol error code.
#[derive(Debug)]
pub struct EngineError {
    pub code: ErrorCode,
    pub message: String,
}

/// One synthesized text.
#[derive(Debug)]
pub struct Speech {
    /// Mono samples in `[-1, 1]`.
    pub pcm: Vec<f32>,
    /// Sample rate in Hz.
    pub sample_rate: u32,
}

/// The voice settings one run replaces; `None` keeps the voice's own value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scales {
    pub length: Option<f32>,
    pub noise: Option<f32>,
    pub noise_w: Option<f32>,
}

/// A loaded voice.
pub trait Engine: Send {
    /// Synthesizes `text`; `speed` > 1 is faster.
    ///
    /// # Errors
    /// The text, the language or the model is not usable.
    fn speak(&mut self, text: &str, speaker: Option<i64>, speed: f32) -> Result<Speech, EngineError>;

    /// [`Engine::speak`] with this run's `scales`. An engine that has no such settings refuses them.
    ///
    /// # Errors
    /// As [`Engine::speak`]; `unsupported` when a scale is given that the engine cannot apply.
    fn speak_scaled(&mut self, text: &str, speaker: Option<i64>, speed: f32, scales: Scales) -> Result<Speech, EngineError> {
        if scales != Scales::default() {
            return Err(EngineError { code: ErrorCode::Unsupported, message: "this voice has no adjustable scales".into() });
        }
        self.speak(text, speaker, speed)
    }
}

/// Loads the voice named by `voice` (the `impl` without the prefix, normalized) from the models directory.
pub type Loader = dyn Fn(&Path, &str) -> Result<Box<dyn Engine>, EngineError>;

/// Failure that ends the session (not a job error, those are protocol `error` messages).
#[derive(Debug)]
pub enum ServeError {
    Protocol(ProtocolError),
    Io(std::io::Error),
}

impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Protocol(e) => write!(f, "protocol: {e}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl From<ProtocolError> for ServeError {
    fn from(e: ProtocolError) -> Self {
        Self::Protocol(e)
    }
}

struct Session<'a> {
    loader: &'a Loader,
    shm_dir: &'a Path,
    next_id: u64,
    loaded: BTreeMap<String, Box<dyn Engine>>,
}

fn error(id: u64, reply_to: u64, job: Option<String>, code: ErrorCode, message: impl Into<String>) -> Message {
    Message::Error(ErrorMessage { id, reply_to: Some(reply_to), job, code, message: message.into(), retryable: None, subcode: None })
}

/// Serve one host connection until `shutdown`, end of input, or a protocol failure.
///
/// # Errors
/// A transport or framing failure; job failures are answered with `error` messages instead.
pub fn serve<R: BufRead, W: Write>(reader: R, mut writer: W, loader: &Loader, shm_dir: &Path) -> Result<(), ServeError> {
    let mut reader = MessageReader::new(reader);
    let mut s = Session { loader, shm_dir, next_id: 1, loaded: BTreeMap::new() };
    while let Some(msg) = reader.next_message()? {
        if let Err(e) = validate(&msg) {
            let reply = error(s.id(), msg.id(), None, ErrorCode::Protocol, e.to_string());
            send(&mut writer, &reply)?;
            continue;
        }
        let stop = matches!(msg, Message::Shutdown(_));
        for reply in s.handle(msg) {
            send(&mut writer, &reply)?;
        }
        if stop {
            return Ok(());
        }
    }
    Ok(())
}

fn send<W: Write>(w: &mut W, m: &Message) -> Result<(), ServeError> {
    write_message(w, m)?;
    w.flush().map_err(ServeError::Io)
}

impl Session<'_> {
    fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn handle(&mut self, msg: Message) -> Vec<Message> {
        match msg {
            Message::Hello(h) => match negotiate(h.protocol, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION) {
                Some(v) => vec![Message::Caps(Caps {
                    id: self.id(),
                    reply_to: h.id,
                    protocol: v,
                    worker: WorkerInfo {
                        name: "cfa4-piper-worker".into(),
                        version: env!("CARGO_PKG_VERSION").into(),
                        license: Some("GPL-3.0-or-later".into()),
                    },
                    impls: Vec::new(),
                    limits: Limits { max_jobs: 1, max_buffer_bytes: Some(MAX_AUDIO_BYTES) },
                    devices: Some(vec![Device::Cpu]),
                    features: None,
                })],
                None => vec![error(self.id(), h.id, None, ErrorCode::Protocol, "no common protocol version")],
            },
            Message::Load(l) => {
                if l.device != Device::Cpu {
                    return vec![error(self.id(), l.id, None, ErrorCode::Unsupported, "only the cpu device is supported")];
                }
                let Some(dir) = l.weights_dir.as_deref() else {
                    return vec![error(self.id(), l.id, None, ErrorCode::InvalidInput, "`weights_dir` is required")];
                };
                let Some(voice) = l.implementation.strip_prefix(IMPL_PREFIX).filter(|v| valid_voice_name(v)) else {
                    return vec![error(self.id(), l.id, None, ErrorCode::Unsupported, format!("`{}` is not a Piper voice", l.implementation))];
                };
                match (self.loader)(Path::new(dir), voice) {
                    Ok(e) => {
                        self.loaded.insert(l.implementation.clone(), e);
                        vec![Message::Loaded(Loaded { id: self.id(), reply_to: l.id, implementation: l.implementation, vram_mb: 0 })]
                    }
                    Err(e) => vec![error(self.id(), l.id, None, e.code, e.message)],
                }
            }
            Message::Unload(u) => {
                self.loaded.remove(&u.implementation);
                vec![self.stats(Some(u.id))]
            }
            Message::Run(r) => self.run(&r),
            Message::Cancel(c) => vec![error(self.id(), c.id, Some(c.job), ErrorCode::Unsupported, "cancel is not supported; the job runs to its end")],
            Message::Shutdown(_) => {
                self.loaded.clear();
                Vec::new()
            }
            other => vec![error(self.id(), other.id(), None, ErrorCode::Protocol, format!("unexpected `{}` from the host", other.kind()))],
        }
    }

    fn stats(&mut self, reply_to: Option<u64>) -> Message {
        let loaded = self.loaded.keys().map(|k| Residency { implementation: k.clone(), device: Device::Cpu, vram_mb: 0 }).collect();
        Message::Stats(Stats { id: self.id(), reply_to, loaded, rss_mb: None })
    }

    fn run(&mut self, r: &Run) -> Vec<Message> {
        let job = Some(r.job.clone());
        let fail = |s: &mut Self, code, m: String| vec![error(s.id(), r.id, job.clone(), code, m)];
        let (Some(text_in), Some(audio_out), Some(info_out)) = (r.inputs.get("text"), r.outputs.get("audio"), r.outputs.get("info")) else {
            return fail(self, ErrorCode::InvalidInput, "needs the `text` input and the `audio` and `info` outputs".into());
        };
        if text_in.kind != BufferKind::Json
            || audio_out.kind != BufferKind::Audio
            || audio_out.format != Some(PixelFormat::PcmF32)
            || info_out.kind != BufferKind::Json
        {
            return fail(self, ErrorCode::InvalidInput, "`text` must be a json buffer, `audio` an audio pcm-f32 buffer and `info` a json buffer".into());
        }
        let param = |name: &str, min: f64, max: f64| match r.params.get(name) {
            None => Ok(None),
            Some(v) => match v.as_f64().filter(|n| n.is_finite() && (min..=max).contains(n)) {
                Some(n) => Ok(Some(n as f32)),
                None => Err(format!("`{name}` must be {min:.1}..={max:.1}")),
            },
        };
        let parsed = (|| {
            let speed = param("speed", 0.5, 2.0)?.unwrap_or(1.0);
            let scales = Scales { length: param("length_scale", 0.5, 2.0)?, noise: param("noise_scale", 0.0, 2.0)?, noise_w: param("noise_w", 0.0, 2.0)? };
            Ok::<_, String>((speed, scales))
        })();
        let (speed, scales) = match parsed {
            Ok(p) => p,
            Err(m) => return fail(self, ErrorCode::InvalidInput, m),
        };
        let (text, speaker) = match read_text(self.shm_dir, text_in) {
            Ok(t) => t,
            Err(m) => return fail(self, ErrorCode::InvalidInput, m),
        };
        let started = Instant::now();
        let Some(engine) = self.loaded.get_mut(&r.implementation) else {
            return fail(self, ErrorCode::Unsupported, format!("`{}` is not loaded", r.implementation));
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.speak_scaled(&text, speaker, speed, scales)));
        let speech = match outcome {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => return fail(self, e.code, e.message),
            Err(_) => return fail(self, ErrorCode::ModelError, "the model stopped unexpectedly".into()),
        };
        let bytes: Vec<u8> = speech.pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        let written = match write_output(self.shm_dir, audio_out, &bytes) {
            Ok(n) => n,
            Err(m) => return fail(self, ErrorCode::InvalidInput, m),
        };
        let info = serde_json::json!({ "sample_rate": speech.sample_rate, "samples": speech.pcm.len() }).to_string();
        let info_written = match write_output(self.shm_dir, info_out, info.as_bytes()) {
            Ok(n) => n,
            Err(m) => return fail(self, ErrorCode::InvalidInput, m),
        };
        let (mut a, mut i) = (audio_out.clone(), info_out.clone());
        a.len = written;
        i.len = info_written;
        let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        vec![Message::Result(RunResult {
            id: self.id(),
            reply_to: r.id,
            job: r.job.clone(),
            outputs: BTreeMap::from([("audio".to_string(), a), ("info".to_string(), i)]),
            metrics: Some(Metrics { elapsed_ms: Some(elapsed), peak_vram_mb: None }),
            watermarked: None,
            state: None,
        })]
    }
}

/// A voice id tail is `[a-z0-9-]{1,63}` (the protocol's `impl` alphabet).
fn valid_voice_name(v: &str) -> bool {
    (1..=63).contains(&v.len()) && v.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn segment(dir: &Path, b: &Buffer) -> Result<std::path::PathBuf, String> {
    let name = b.shm.strip_prefix('/').filter(|n| !n.contains('/') && !n.is_empty()).ok_or("bad shared-memory name")?;
    Ok(dir.join(name))
}

fn read_text(dir: &Path, b: &Buffer) -> Result<(String, Option<i64>), String> {
    if b.len == 0 || b.len > MAX_TEXT_BYTES {
        return Err("`text.len` must be 1..=65536 bytes".into());
    }
    let mut f = OpenOptions::new().read(true).open(segment(dir, b)?).map_err(|e| format!("cannot open the text segment: {e}"))?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    if b.offset.checked_add(b.len).is_none_or(|end| end > size) {
        return Err("the text buffer lies outside its segment".into());
    }
    f.seek(SeekFrom::Start(b.offset)).map_err(|e| e.to_string())?;
    let mut bytes = vec![0u8; usize::try_from(b.len).map_err(|e| e.to_string())?];
    f.read_exact(&mut bytes).map_err(|e| format!("cannot read the text segment: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| format!("`text` is not valid JSON: {e}"))?;
    let text = v.get("text").and_then(serde_json::Value::as_str).filter(|t| !t.trim().is_empty()).ok_or("`text.text` must be a non-empty string")?;
    let speaker = match v.get("speaker") {
        None | Some(serde_json::Value::Null) => None,
        Some(s) => Some(s.as_i64().filter(|n| (0..=4096).contains(n)).ok_or("`text.speaker` must be 0..=4096")?),
    };
    Ok((text.to_string(), speaker))
}

fn write_output(dir: &Path, b: &Buffer, data: &[u8]) -> Result<u64, String> {
    let n = u64::try_from(data.len()).map_err(|e| e.to_string())?;
    if n > b.len || n > MAX_AUDIO_BYTES {
        return Err(format!("the output ({n} bytes) does not fit the output buffer ({} bytes)", b.len));
    }
    let mut f = OpenOptions::new().write(true).open(segment(dir, b)?).map_err(|e| format!("cannot open the output segment: {e}"))?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    if b.offset.checked_add(b.len).is_none_or(|end| end > size) {
        return Err("the output buffer lies outside its segment".into());
    }
    f.seek(SeekFrom::Start(b.offset)).map_err(|e| e.to_string())?;
    f.write_all(data).map_err(|e| format!("cannot write the output segment: {e}"))?;
    Ok(n)
}
