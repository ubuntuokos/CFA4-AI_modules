//! Speech worker (AI-MOVE 2a): the host-side `Transcriber` contract over the CFA4 AI worker
//! protocol v3 (`cfa4-sdk`, `docs/protocol.md`).
//!
//! * `impl` ids are the catalogue ids of `cfa4_speech::models` (`whisper-base`, …).
//! * `load.weights_dir` is the user's models directory; nothing is downloaded here, a missing
//!   model is `model_missing` (the host offers the download), never a fallback.
//! * `run.inputs.audio`: `audio` buffer, `pcm-f32`, mono 16 kHz, little endian, in the shared
//!   memory segment `/cfa4-ai-<name>` (read as the file `/dev/shm/cfa4-ai-<name>`, no `unsafe`).
//! * `run.outputs.transcript`: `json` buffer; the worker writes the UTF-8 JSON of a
//!   `cfa4_project::Transcript` (times in ticks, as stored in the project) at its offset and
//!   returns it with `len` set to the bytes written. A transcript that does not fit is
//!   `invalid_input`. (Protocol §2 says output length cannot change; a JSON size is unknown in
//!   advance, so the segment is the maximum and `len` is the used part: to be confirmed in 3.)
//! * `run.params`: `language` (string, optional), `diarize` (bool, default true),
//!   `max_speakers` (1..=64, default 6).
//!
//! * `silero-vad` (AI-MOVE 2a, VAD): `run.inputs.audio` as above; `run.outputs.vad` is a `json`
//!   buffer holding `{"window_samples":512,"sample_rate":16000,"probabilities":[..],"voiced":[..],
//!   "silence":[{"start":ticks,"duration":ticks}]}` (the model's 32 ms windows, hysteresis flags,
//!   and the silent regions of `cfa4_speech::vad::silence_regions_from_voiced`). `run.params`:
//!   `min_silence` seconds (default 0.5), `padding` seconds (default 0.1). The model is the
//!   user's own download (`silero-vad` in the models directory); a missing one is `model_missing`.
//!
//! Single job at a time; `cancel` is not offered (features: `progress` only).

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use cfa4_ai_protocol::{
    Buffer, BufferKind, Caps, Device, ErrorCode, ErrorMessage, Feature, Limits, Loaded, MIN_PROTOCOL_VERSION, Message, MessageReader, Metrics,
    PROTOCOL_VERSION, PixelFormat, Progress, ProtocolError, Residency, Run, RunResult, Stats, WorkerInfo, negotiate, validate, write_message,
};
use cfa4_speech::{Options, SpeechError, Transcriber};

/// Where POSIX shared-memory segments appear on Linux.
pub const SHM_DIR: &str = "/dev/shm";
/// Largest audio input accepted (16 kHz mono f32: about 6 hours).
pub const MAX_AUDIO_BYTES: u64 = 1 << 30;
/// Largest transcript the worker writes.
pub const MAX_OUTPUT_BYTES: u64 = 64 << 20;

/// Loads the transcriber of catalogue model `id` from the models directory.
pub type Loader = dyn Fn(&Path, &str) -> Result<Arc<dyn Transcriber>, SpeechError>;

/// The Silero VAD model id (`cfa4_speech::vad::silero::MODEL.id`), also an `impl` id of this worker.
pub const VAD_ID: &str = "silero-vad";

/// A speech detector: speech probability per [`cfa4_speech::vad::silero::WINDOW`]-sample window.
pub trait VoiceDetector: Send + Sync {
    /// Probability of every window of `audio` (16 kHz mono), the last one zero padded.
    ///
    /// # Errors
    /// The model failed.
    fn probabilities(&self, audio: &[f32]) -> Result<Vec<f32>, SpeechError>;
}

/// Loads the voice detector from the models directory.
pub type VadLoader = dyn Fn(&Path) -> Result<Arc<dyn VoiceDetector>, SpeechError>;

#[cfg(feature = "silero")]
impl VoiceDetector for cfa4_speech::vad::silero::SileroVad {
    fn probabilities(&self, audio: &[f32]) -> Result<Vec<f32>, SpeechError> {
        Self::probabilities(self, audio)
    }
}

/// The Silero VAD model of the models directory (feature `silero`).
///
/// # Errors
/// `NotInstalled` when the model is not downloaded (or modified), `Unavailable` without the feature.
pub fn load_silero(models_dir: &Path) -> Result<Arc<dyn VoiceDetector>, SpeechError> {
    #[cfg(feature = "silero")]
    {
        Ok(Arc::new(cfa4_speech::vad::silero::SileroVad::load(models_dir)?))
    }
    #[cfg(not(feature = "silero"))]
    {
        let _ = models_dir;
        Err(SpeechError::Unavailable("built without the `silero` feature".into()))
    }
}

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
    vad_loader: &'a VadLoader,
    vads: BTreeMap<String, Arc<dyn VoiceDetector>>,
    shm_dir: &'a Path,
    next_id: u64,
    loaded: BTreeMap<String, Arc<dyn Transcriber>>,
}

fn error(id: u64, reply_to: u64, job: Option<String>, code: ErrorCode, message: impl Into<String>) -> Message {
    Message::Error(ErrorMessage { id, reply_to: Some(reply_to), job, code, message: message.into(), retryable: None, subcode: None })
}

/// Serve one host connection until `shutdown`, end of input, or a protocol failure.
///
/// # Errors
/// A transport or framing failure; job failures are answered with `error` messages instead.
pub fn serve<R: BufRead, W: Write>(reader: R, writer: W, loader: &Loader, shm_dir: &Path) -> Result<(), ServeError> {
    serve_with_vad(reader, writer, loader, &load_silero, shm_dir)
}

/// [`serve`] with an explicit voice-detector loader (tests use a fixed one).
///
/// # Errors
/// A transport or framing failure; job failures are answered with `error` messages instead.
pub fn serve_with_vad<R: BufRead, W: Write>(reader: R, mut writer: W, loader: &Loader, vad_loader: &VadLoader, shm_dir: &Path) -> Result<(), ServeError> {
    let mut reader = MessageReader::new(reader);
    let mut s = Session { loader, vad_loader, vads: BTreeMap::new(), shm_dir, next_id: 1, loaded: BTreeMap::new() };
    while let Some(msg) = reader.next_message()? {
        if let Err(e) = validate(&msg) {
            let reply = error(s.id(), msg.id(), None, ErrorCode::Protocol, e.to_string());
            send(&mut writer, &reply)?;
            continue;
        }
        let stop = matches!(msg, Message::Shutdown(_));
        for reply in s.handle(msg, &mut writer)? {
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

    fn handle<W: Write>(&mut self, msg: Message, w: &mut W) -> Result<Vec<Message>, ServeError> {
        Ok(match msg {
            Message::Hello(h) => match negotiate(h.protocol, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION) {
                Some(v) => vec![Message::Caps(Caps {
                    id: self.id(),
                    reply_to: h.id,
                    protocol: v,
                    worker: WorkerInfo {
                        name: "cfa4-speech-worker".into(),
                        version: env!("CARGO_PKG_VERSION").into(),
                        license: Some("GPL-3.0-or-later".into()),
                    },
                    impls: cfa4_speech::models::catalogue().iter().map(|m| m.id.to_string()).chain(std::iter::once(VAD_ID.to_string())).collect(),
                    limits: Limits { max_jobs: 1, max_buffer_bytes: Some(MAX_AUDIO_BYTES) },
                    devices: Some(vec![Device::Cpu]),
                    features: Some(vec![Feature::Progress]),
                })],
                None => vec![error(self.id(), h.id, None, ErrorCode::Protocol, "no common protocol version")],
            },
            Message::Load(l) => {
                if l.device != Device::Cpu {
                    return Ok(vec![error(self.id(), l.id, None, ErrorCode::Unsupported, "only the cpu device is supported")]);
                }
                let Some(dir) = l.weights_dir.as_deref() else {
                    return Ok(vec![error(self.id(), l.id, None, ErrorCode::InvalidInput, "`weights_dir` is required")]);
                };
                if l.implementation == VAD_ID {
                    return Ok(match (self.vad_loader)(Path::new(dir)) {
                        Ok(v) => {
                            self.vads.insert(VAD_ID.to_string(), v);
                            vec![Message::Loaded(Loaded { id: self.id(), reply_to: l.id, implementation: l.implementation, vram_mb: 0 })]
                        }
                        Err(e) => vec![error(self.id(), l.id, None, speech_code(&e), e.to_string())],
                    });
                }
                match (self.loader)(Path::new(dir), &l.implementation) {
                    Ok(t) => {
                        self.loaded.insert(l.implementation.clone(), t);
                        vec![Message::Loaded(Loaded { id: self.id(), reply_to: l.id, implementation: l.implementation, vram_mb: 0 })]
                    }
                    Err(e) => vec![error(self.id(), l.id, None, speech_code(&e), e.to_string())],
                }
            }
            Message::Unload(u) => {
                self.loaded.remove(&u.implementation);
                self.vads.remove(&u.implementation);
                vec![self.stats(Some(u.id))]
            }
            Message::Run(r) => self.run(r, w)?,
            Message::Cancel(c) => vec![error(self.id(), c.id, Some(c.job), ErrorCode::Unsupported, "cancel is not supported; the job runs to its end")],
            Message::Shutdown(_) => {
                self.loaded.clear();
                self.vads.clear();
                Vec::new()
            }
            other => vec![error(self.id(), other.id(), None, ErrorCode::Protocol, format!("unexpected `{}` from the host", other.kind()))],
        })
    }

    fn stats(&mut self, reply_to: Option<u64>) -> Message {
        let loaded = self.loaded.keys().chain(self.vads.keys()).map(|k| Residency { implementation: k.clone(), device: Device::Cpu, vram_mb: 0 }).collect();
        Message::Stats(Stats { id: self.id(), reply_to, loaded, rss_mb: None })
    }

    fn run<W: Write>(&mut self, r: Run, w: &mut W) -> Result<Vec<Message>, ServeError> {
        let job = Some(r.job.clone());
        let fail = |s: &mut Self, code, m: String| Ok(vec![error(s.id(), r.id, job.clone(), code, m)]);
        if let Some(v) = self.vads.get(&r.implementation).cloned() {
            return self.run_vad(&r, &v);
        }
        let Some(t) = self.loaded.get(&r.implementation).cloned() else {
            return fail(self, ErrorCode::Unsupported, format!("`{}` is not loaded", r.implementation));
        };
        let (Some(input), Some(output)) = (r.inputs.get("audio"), r.outputs.get("transcript")) else {
            return fail(self, ErrorCode::InvalidInput, "needs the `audio` input and the `transcript` output".into());
        };
        if input.kind != BufferKind::Audio || input.format != Some(PixelFormat::PcmF32) || output.kind != BufferKind::Json {
            return fail(self, ErrorCode::InvalidInput, "`audio` must be an audio pcm-f32 buffer and `transcript` a json buffer".into());
        }
        let opts = match options(&r.params) {
            Ok(o) => o,
            Err(m) => return fail(self, ErrorCode::InvalidInput, m),
        };
        let audio = match read_audio(self.shm_dir, input) {
            Ok(a) => a,
            Err(m) => return fail(self, ErrorCode::InvalidInput, m),
        };
        let started = Instant::now();
        let (job_id, req_id) = (r.job.clone(), r.id);
        let mut progress_failed: Option<ServeError> = None;
        let mut next = self.next_id;
        let mut report = |f: f32, stage: &str| {
            let msg = Message::Progress(Progress {
                id: next,
                reply_to: req_id,
                job: job_id.clone(),
                done: (f.clamp(0.0, 1.0) * 1000.0) as u64,
                total: 1000,
                stage: Some(stage.to_string()),
            });
            next = next.saturating_add(1);
            if progress_failed.is_none()
                && let Err(e) = send(w, &msg)
            {
                progress_failed = Some(e);
            }
            progress_failed.is_none()
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| t.transcribe(&audio, &opts, &mut report)));
        self.next_id = next;
        if let Some(e) = progress_failed {
            return Err(e);
        }
        let transcript = match outcome {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => return fail(self, speech_code(&e), e.to_string()),
            Err(_) => return fail(self, ErrorCode::ModelError, "the model stopped unexpectedly".into()),
        };
        let json = match serde_json::to_vec(&transcript) {
            Ok(j) => j,
            Err(e) => return fail(self, ErrorCode::ModelError, e.to_string()),
        };
        let written = match write_output(self.shm_dir, output, &json) {
            Ok(n) => n,
            Err(m) => return fail(self, ErrorCode::InvalidInput, m),
        };
        let mut out = output.clone();
        out.len = written;
        let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(vec![Message::Result(RunResult {
            id: self.id(),
            reply_to: r.id,
            job: r.job,
            outputs: BTreeMap::from([("transcript".to_string(), out)]),
            metrics: Some(Metrics { elapsed_ms: Some(elapsed), peak_vram_mb: None }),
            watermarked: None,
            state: None,
        })])
    }
}

impl Session<'_> {
    fn run_vad(&mut self, r: &Run, vad: &Arc<dyn VoiceDetector>) -> Result<Vec<Message>, ServeError> {
        let job = Some(r.job.clone());
        let fail = |s: &mut Self, code, m: String| Ok(vec![error(s.id(), r.id, job.clone(), code, m)]);
        let (Some(input), Some(output)) = (r.inputs.get("audio"), r.outputs.get("vad")) else {
            return fail(self, ErrorCode::InvalidInput, "needs the `audio` input and the `vad` output".into());
        };
        if input.kind != BufferKind::Audio || input.format != Some(PixelFormat::PcmF32) || output.kind != BufferKind::Json {
            return fail(self, ErrorCode::InvalidInput, "`audio` must be an audio pcm-f32 buffer and `vad` a json buffer".into());
        }
        let params = match silence_params(&r.params) {
            Ok(p) => p,
            Err(m) => return fail(self, ErrorCode::InvalidInput, m),
        };
        let audio = match read_audio(self.shm_dir, input) {
            Ok(a) => a,
            Err(m) => return fail(self, ErrorCode::InvalidInput, m),
        };
        let started = Instant::now();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| vad.probabilities(&audio)));
        let probabilities = match outcome {
            Ok(Ok(p)) => p,
            Ok(Err(e)) => return fail(self, speech_code(&e), e.to_string()),
            Err(_) => return fail(self, ErrorCode::ModelError, "the model stopped unexpectedly".into()),
        };
        let voiced = cfa4_speech::vad::silero::voiced(&probabilities);
        let silence: Vec<serde_json::Value> = cfa4_speech::vad::silence_regions_from_voiced(&voiced, VAD_WINDOW, audio.len(), &params)
            .into_iter()
            .map(|(start, duration)| serde_json::json!({ "start": start, "duration": duration }))
            .collect();
        let json = match serde_json::to_vec(&serde_json::json!({
            "window_samples": VAD_WINDOW,
            "sample_rate": 16_000,
            "probabilities": probabilities,
            "voiced": voiced,
            "silence": silence,
        })) {
            Ok(j) => j,
            Err(e) => return fail(self, ErrorCode::ModelError, e.to_string()),
        };
        let written = match write_output(self.shm_dir, output, &json) {
            Ok(n) => n,
            Err(m) => return fail(self, ErrorCode::InvalidInput, m),
        };
        let mut out = output.clone();
        out.len = written;
        let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(vec![Message::Result(RunResult {
            id: self.id(),
            reply_to: r.id,
            job: r.job.clone(),
            outputs: BTreeMap::from([("vad".to_string(), out)]),
            metrics: Some(Metrics { elapsed_ms: Some(elapsed), peak_vram_mb: None }),
            watermarked: None,
            state: None,
        })])
    }
}

/// Samples per detector window (Silero: 512, 32 ms at 16 kHz).
const VAD_WINDOW: usize = cfa4_speech::vad::silero::WINDOW;

fn silence_params(p: &cfa4_ai_protocol::Params) -> Result<cfa4_speech::vad::SilenceParams, String> {
    let mut o = cfa4_speech::vad::SilenceParams::default();
    for (key, slot) in [("min_silence", &mut o.min_silence), ("padding", &mut o.padding)] {
        if let Some(v) = p.get(key) {
            let s = v.as_f64().filter(|s| s.is_finite() && (0.0..=3600.0).contains(s)).ok_or(format!("`{key}` must be 0..=3600 seconds"))?;
            *slot = cfa4_speech::seconds_tick(s);
        }
    }
    Ok(o)
}

fn speech_code(e: &SpeechError) -> ErrorCode {
    match e {
        SpeechError::NotInstalled(_) => ErrorCode::ModelMissing,
        SpeechError::UnknownModel(_) | SpeechError::Unavailable(_) => ErrorCode::Unsupported,
        SpeechError::Cancelled => ErrorCode::Cancelled,
        SpeechError::Model(_) | SpeechError::Download(_) | SpeechError::Io(_) => ErrorCode::ModelError,
    }
}

fn options(p: &cfa4_ai_protocol::Params) -> Result<Options, String> {
    let mut o = Options::default();
    if let Some(v) = p.get("language") {
        let s = v.as_str().filter(|s| !s.is_empty() && s.len() <= 8 && s.chars().all(|c| c.is_ascii_alphabetic() || c == '-'));
        o.language = Some(s.ok_or("`language` must be a short language code")?.to_string());
    }
    if let Some(v) = p.get("diarize") {
        o.diarize = v.as_bool().ok_or("`diarize` must be a boolean")?;
    }
    if let Some(v) = p.get("max_speakers") {
        let n = v.as_u64().filter(|n| (1..=64).contains(n)).ok_or("`max_speakers` must be 1..=64")?;
        o.max_speakers = usize::try_from(n).unwrap_or(6);
    }
    Ok(o)
}

fn segment(dir: &Path, b: &Buffer) -> Result<std::path::PathBuf, String> {
    let name = b.shm.strip_prefix('/').filter(|n| !n.contains('/') && !n.is_empty()).ok_or("bad shared-memory name")?;
    Ok(dir.join(name))
}

fn read_audio(dir: &Path, b: &Buffer) -> Result<Vec<f32>, String> {
    if b.len > MAX_AUDIO_BYTES || !b.len.is_multiple_of(4) {
        return Err("`audio.len` must be a multiple of 4 and at most 1 GiB".into());
    }
    let mut f = OpenOptions::new().read(true).open(segment(dir, b)?).map_err(|e| format!("cannot open the audio segment: {e}"))?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    if b.offset.checked_add(b.len).is_none_or(|end| end > size) {
        return Err("the audio buffer lies outside its segment".into());
    }
    f.seek(SeekFrom::Start(b.offset)).map_err(|e| e.to_string())?;
    let mut bytes = vec![0u8; usize::try_from(b.len).map_err(|e| e.to_string())?];
    f.read_exact(&mut bytes).map_err(|e| format!("cannot read the audio segment: {e}"))?;
    Ok(bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

fn write_output(dir: &Path, b: &Buffer, json: &[u8]) -> Result<u64, String> {
    let n = u64::try_from(json.len()).map_err(|e| e.to_string())?;
    if n > b.len || n > MAX_OUTPUT_BYTES {
        return Err(format!("the transcript ({n} bytes) does not fit the output buffer ({} bytes)", b.len));
    }
    let mut f = OpenOptions::new().write(true).open(segment(dir, b)?).map_err(|e| format!("cannot open the output segment: {e}"))?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    if b.offset.checked_add(b.len).is_none_or(|end| end > size) {
        return Err("the output buffer lies outside its segment".into());
    }
    f.seek(SeekFrom::Start(b.offset)).map_err(|e| e.to_string())?;
    f.write_all(json).map_err(|e| format!("cannot write the output segment: {e}"))?;
    Ok(n)
}
