//! LLM worker (LLM-F2b of CFA4-DEV-OPENSET-LLM-002): the host-side text-generation contract over
//! the CFA4 AI worker protocol v5 (`cfa4-sdk`, `docs/protocol.md`).
//!
//! * `impl` is [`IMPL_ID`]. `load.weights_dir` is the model's own folder in the user's model
//!   store; it must hold exactly one `*.gguf` file (none: `model_missing`; several:
//!   `invalid_input`). Nothing is downloaded here (AGENTS.md R4.7); the hash and licence checks
//!   belong to the model manager.
//! * `run.inputs.prompt`: `json` buffer, `utf8-json`: `{"messages":[{"role","content"}, ..]}`
//!   (roles `system`, `user`, `assistant`; at most 256 messages, 8 MiB in all).
//! * `run.outputs.text`: `json` buffer; the worker writes `{"text","reasoning","finish_reason",
//!   "usage"}` at its offset and returns it with `len` set to the bytes written (like the speech
//!   worker: the segment is the maximum).
//! * `run.params`: `max_tokens` (1..=262144, default 1024), `temperature` (0..=2, default 0),
//!   `thinking` (bool, optional: the model's thinking mode), `timeout_s` (1..=86400, default
//!   3600). `run.seed` is passed on.
//! * Streaming (protocol 5, feature `stream`): the answer and the thinking text go out as
//!   `partial` messages (`channel` `answer` or `reasoning`), coalesced to about 25 per second.
//!   The `result` carries the complete text either way.
//! * `cancel` stops the generation at once (the server connection is closed); a thinking budget
//!   that ran out before any answer is `model_error` with subcode `reasoning_exhausted`.
//!
//! One job at a time (`max_jobs` 1). The engine itself is a child process behind the [`Backend`]
//! trait ([`LlamaServerBackend`]); tests use a fake server on a Unix socket.

pub mod confine;
pub mod http;
/// The vLLM and SGLang providers behind `RuntimeProviderFactory` (CFA4-MODEL-RUNTIME-MANAGER-001 MR-07).
pub mod openai;
/// The runtime provider behind `RuntimeProviderFactory` (CFA4-MODEL-RUNTIME-MANAGER-001 MR-04).
pub mod provider;
pub mod server;

use std::collections::{BTreeMap, VecDeque};
use std::fs::OpenOptions;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use cfa4_ai_protocol::{
    Buffer, BufferKind, Caps, Device, ErrorCode, ErrorMessage, Feature, Limits, Loaded, MIN_PROTOCOL_VERSION, Message, MessageReader, Metrics,
    PROTOCOL_VERSION, Partial, PartialChannel, PixelFormat, ProtocolError, Residency, Run, RunResult, Stats, WorkerInfo, negotiate, validate, write_message,
};
use serde_json::{Value, json};

pub use server::{LlamaServerBackend, LlamaServerConfig, cpu_path};

/// The only `impl` id of this worker.
pub const IMPL_ID: &str = "llm-llamacpp";
/// Where POSIX shared-memory segments appear on Linux.
pub const SHM_DIR: &str = "/dev/shm";
/// Largest prompt buffer accepted.
pub const MAX_INPUT_BYTES: u64 = 8 << 20;
/// Largest result the worker writes.
pub const MAX_OUTPUT_BYTES: u64 = 64 << 20;
/// Largest generated text kept (answer and thinking together).
pub const MAX_TEXT_BYTES: usize = 32 << 20;
/// Most messages in a prompt.
pub const MAX_MESSAGES: usize = 256;
/// Streaming messages go out at most this often.
const FLUSH_EVERY: Duration = Duration::from_millis(40);

/// A piece of generated text (or a quiet moment) handed to the caller of [`Model::generate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chunk<'a> {
    /// Nothing arrived for a short while: the caller may look for a cancel.
    Tick,
    /// Next piece of the answer.
    Answer(&'a str),
    /// Next piece of the thinking text.
    Reasoning(&'a str),
}

/// How a generation ended normally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finish {
    /// `stop`, `length`, ... as the server reports it.
    pub reason: String,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
}

/// Why a generation failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenError {
    /// The sink asked to stop.
    Cancelled,
    /// Out of memory (host RAM or VRAM).
    Oom(String),
    /// The engine process died or the connection broke.
    Crash(String),
    /// The server refused or failed the request.
    Model(String),
    /// The deadline passed.
    Timeout,
}

/// Why loading a model failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// No model file in the folder.
    Missing(String),
    /// The folder or settings are not usable.
    Invalid(String),
    /// Not available here (no engine binary configured, device not offered).
    Unsupported(String),
    Oom(String),
    Crash(String),
    /// The engine did not become ready, or reported a failure.
    Failed(String),
    /// The host asked to stop (shutdown) while loading.
    Aborted,
}

/// A loaded model: one text generation at a time.
pub trait Model: Send {
    /// Generates the answer to `body` (an OpenAI-style chat request without transport details).
    /// Text goes to `sink`; when it returns `false` the generation stops with
    /// [`GenError::Cancelled`].
    ///
    /// # Errors
    /// See [`GenError`].
    fn generate(&mut self, body: &Value, deadline: Instant, sink: &mut dyn FnMut(Chunk<'_>) -> bool) -> Result<Finish, GenError>;

    /// Where the model really runs, if that can differ from what was asked.
    fn device(&self) -> Option<Device> {
        None
    }

    /// Resident set of the engine process in MiB, if known.
    fn rss_mb(&self) -> Option<u64> {
        None
    }
}

/// Starts models. `abort` is polled while waiting for the engine; `true` means stop loading.
pub trait Backend: Send {
    /// # Errors
    /// See [`LoadError`].
    fn load(&self, weights_dir: &Path, device: Device, abort: &dyn Fn() -> bool) -> Result<Box<dyn Model>, LoadError>;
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

enum Incoming {
    Msg(Message),
    Failed(ProtocolError),
    End,
}

fn spawn_reader<R: BufRead + Send + 'static>(reader: R, tx: Sender<Incoming>) {
    std::thread::spawn(move || {
        let mut reader = MessageReader::new(reader);
        loop {
            let item = match reader.next_message() {
                Ok(Some(m)) => Incoming::Msg(m),
                Ok(None) => Incoming::End,
                Err(e) => Incoming::Failed(e),
            };
            let last = !matches!(item, Incoming::Msg(_));
            if tx.send(item).is_err() || last {
                return;
            }
        }
    });
}

struct Session<W: Write> {
    writer: W,
    rx: Receiver<Incoming>,
    pending: VecDeque<Incoming>,
    next_id: u64,
    backend: Box<dyn Backend>,
    shm_dir: PathBuf,
    protocol: u32,
    model: Option<(Device, Box<dyn Model>)>,
}

fn error_msg(id: u64, reply_to: u64, job: Option<String>, code: ErrorCode, message: impl Into<String>, subcode: Option<&str>) -> Message {
    let retryable = matches!(code, ErrorCode::Crash | ErrorCode::ModelError).then_some(true);
    Message::Error(ErrorMessage { id, reply_to: Some(reply_to), job, code, message: message.into(), retryable, subcode: subcode.map(str::to_string) })
}

/// Serve one host connection until `shutdown`, end of input, or a protocol failure.
///
/// # Errors
/// A transport or framing failure; job failures are answered with `error` messages instead.
pub fn serve<R, W>(reader: R, writer: W, backend: Box<dyn Backend>, shm_dir: &Path) -> Result<(), ServeError>
where
    R: BufRead + Send + 'static,
    W: Write,
{
    let (tx, rx) = channel();
    spawn_reader(reader, tx);
    let mut s =
        Session { writer, rx, pending: VecDeque::new(), next_id: 1, backend, shm_dir: shm_dir.to_path_buf(), protocol: MIN_PROTOCOL_VERSION, model: None };
    loop {
        let incoming = match s.pending.pop_front() {
            Some(i) => i,
            None => match s.rx.recv() {
                Ok(i) => i,
                Err(_) => return Ok(()),
            },
        };
        match incoming {
            Incoming::End => return Ok(()),
            Incoming::Failed(ProtocolError::Io(e)) => return Err(ServeError::Io(e)),
            Incoming::Failed(e) => {
                let id = s.id();
                s.send(&error_msg(id, 0, None, ErrorCode::Protocol, e.to_string(), None))?;
                return Err(ServeError::Protocol(e));
            }
            Incoming::Msg(msg) => {
                if let Err(e) = validate(&msg) {
                    let id = s.id();
                    s.send(&error_msg(id, msg.id(), None, ErrorCode::Protocol, e.to_string(), None))?;
                    continue;
                }
                let stop = matches!(msg, Message::Shutdown(_));
                if s.handle(msg)? || stop {
                    s.model = None;
                    return Ok(());
                }
            }
        }
    }
}

impl<W: Write> Session<W> {
    fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn send(&mut self, m: &Message) -> Result<(), ServeError> {
        write_message(&mut self.writer, m)?;
        Ok(())
    }

    fn fail(&mut self, reply_to: u64, job: Option<String>, code: ErrorCode, message: impl Into<String>, subcode: Option<&str>) -> Result<(), ServeError> {
        let id = self.id();
        self.send(&error_msg(id, reply_to, job, code, message, subcode))
    }

    fn stats(&mut self, reply_to: Option<u64>) -> Message {
        let loaded = self.model.iter().map(|(d, _)| Residency { implementation: IMPL_ID.to_string(), device: *d, vram_mb: 0 }).collect();
        let rss_mb = self.model.as_ref().and_then(|(_, m)| m.rss_mb());
        Message::Stats(Stats { id: self.id(), reply_to, loaded, rss_mb })
    }

    /// Handles one host message; `Ok(true)` means the session is over (shutdown during a run).
    fn handle(&mut self, msg: Message) -> Result<bool, ServeError> {
        match msg {
            Message::Hello(h) => match negotiate(h.protocol, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION) {
                Some(v) => {
                    self.protocol = v;
                    let mut features = vec![Feature::Cancel];
                    if v >= 5 {
                        features.push(Feature::Stream);
                    }
                    let caps = Message::Caps(Caps {
                        id: self.id(),
                        reply_to: h.id,
                        protocol: v,
                        worker: WorkerInfo {
                            name: "cfa4-llm-worker".into(),
                            version: env!("CARGO_PKG_VERSION").into(),
                            license: Some("GPL-3.0-or-later".into()),
                        },
                        impls: vec![IMPL_ID.to_string()],
                        limits: Limits { max_jobs: 1, max_buffer_bytes: Some(MAX_OUTPUT_BYTES) },
                        devices: None,
                        features: (v >= 2).then_some(features),
                    });
                    self.send(&caps)?;
                }
                None => self.fail(h.id, None, ErrorCode::Protocol, "no common protocol version", None)?,
            },
            Message::Load(l) => self.load(&l)?,
            Message::Unload(u) => {
                if u.implementation == IMPL_ID {
                    self.model = None;
                }
                let stats = self.stats(Some(u.id));
                self.send(&stats)?;
            }
            Message::Run(r) => return self.run(r),
            Message::Cancel(_) => {} // nothing running: the host raced the end of the job
            Message::Shutdown(_) => return Ok(true),
            other => {
                let id = other.id();
                self.fail(id, None, ErrorCode::Protocol, format!("unexpected `{}` from the host", other.kind()), None)?;
            }
        }
        Ok(false)
    }

    fn load(&mut self, l: &cfa4_ai_protocol::Load) -> Result<(), ServeError> {
        if l.implementation != IMPL_ID {
            return self.fail(l.id, None, ErrorCode::Unsupported, format!("unknown impl `{}`", l.implementation), None);
        }
        let Some(dir) = l.weights_dir.as_deref() else {
            return self.fail(l.id, None, ErrorCode::InvalidInput, "`weights_dir` is required", None);
        };
        // A model already resident is replaced: free it first so the new one has the memory.
        self.model = None;
        let outcome = {
            let (rx, pending) = (&self.rx, std::cell::RefCell::new(&mut self.pending));
            let abort = || loop {
                match rx.try_recv() {
                    Ok(Incoming::Msg(Message::Shutdown(s))) => {
                        pending.borrow_mut().push_back(Incoming::Msg(Message::Shutdown(s)));
                        return true;
                    }
                    Ok(other) => pending.borrow_mut().push_back(other),
                    Err(TryRecvError::Empty) => return false,
                    Err(TryRecvError::Disconnected) => return true,
                }
            };
            self.backend.load(Path::new(dir), l.device, &abort)
        };
        match outcome {
            Ok(m) => {
                self.model = Some((m.device().unwrap_or(l.device), m));
                let id = self.id();
                self.send(&Message::Loaded(Loaded { id, reply_to: l.id, implementation: l.implementation.clone(), vram_mb: 0 }))
            }
            Err(LoadError::Aborted) => Ok(()),
            Err(e) => {
                let (code, m) = match e {
                    LoadError::Missing(m) => (ErrorCode::ModelMissing, m),
                    LoadError::Invalid(m) => (ErrorCode::InvalidInput, m),
                    LoadError::Unsupported(m) => (ErrorCode::Unsupported, m),
                    LoadError::Oom(m) => (ErrorCode::Oom, m),
                    LoadError::Crash(m) => (ErrorCode::Crash, m),
                    LoadError::Failed(m) => (ErrorCode::ModelError, m),
                    LoadError::Aborted => return Ok(()),
                };
                self.fail(l.id, None, code, m, None)
            }
        }
    }

    fn run(&mut self, r: Run) -> Result<bool, ServeError> {
        let job = Some(r.job.clone());
        if r.implementation != IMPL_ID || self.model.is_none() {
            self.fail(r.id, job, ErrorCode::Unsupported, format!("`{}` is not loaded", r.implementation), None)?;
            return Ok(false);
        }
        let (Some(input), Some(output)) = (r.inputs.get("prompt"), r.outputs.get("text")) else {
            self.fail(r.id, job, ErrorCode::InvalidInput, "needs the `prompt` input and the `text` output", None)?;
            return Ok(false);
        };
        if input.kind != BufferKind::Json || input.format != Some(PixelFormat::Utf8Json) || output.kind != BufferKind::Json {
            self.fail(r.id, job, ErrorCode::InvalidInput, "`prompt` must be a utf8-json buffer and `text` a json buffer", None)?;
            return Ok(false);
        }
        let (body, timeout) = match build_request(&self.shm_dir, input, &r) {
            Ok(b) => b,
            Err(m) => {
                self.fail(r.id, job, ErrorCode::InvalidInput, m, None)?;
                return Ok(false);
            }
        };
        let started = Instant::now();
        let Some((device, mut model)) = self.model.take() else { return Ok(false) };
        let mut ctx = RunCtx {
            w: &mut self.writer,
            next_id: &mut self.next_id,
            rx: &self.rx,
            pending: &mut self.pending,
            job: r.job.clone(),
            req_id: r.id,
            streaming: self.protocol >= 5,
            seq: 0,
            answer: String::new(),
            reasoning: String::new(),
            buf: String::new(),
            buf_channel: None,
            last_flush: Instant::now(),
            cancelled: false,
            shutdown: false,
            too_long: false,
            io_failed: None,
        };
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| model.generate(&body, started + timeout, &mut |c| ctx.on_chunk(c))));
        ctx.flush();
        let RunCtx { answer, reasoning, cancelled, shutdown, too_long, io_failed, .. } = ctx;
        if let Some(e) = io_failed {
            return Err(ServeError::Io(e));
        }
        if shutdown {
            return Ok(true);
        }
        let (code, message, subcode, keep_model) = match outcome {
            Err(_) => (ErrorCode::ModelError, "the engine stopped unexpectedly".to_string(), None, false),
            Ok(Err(GenError::Cancelled)) if cancelled => (ErrorCode::Cancelled, "cancelled by the host".to_string(), None, true),
            Ok(Err(GenError::Cancelled)) if too_long => (ErrorCode::ModelError, "the generated text is too long".to_string(), Some("output_too_long"), true),
            Ok(Err(GenError::Cancelled)) => (ErrorCode::Cancelled, "cancelled".to_string(), None, true),
            Ok(Err(GenError::Oom(m))) => (ErrorCode::Oom, m, None, false),
            Ok(Err(GenError::Crash(m))) => (ErrorCode::Crash, m, None, false),
            Ok(Err(GenError::Model(m))) => (ErrorCode::ModelError, m, None, true),
            Ok(Err(GenError::Timeout)) => (ErrorCode::ModelError, format!("no result within {} s", timeout.as_secs()), Some("timeout"), true),
            Ok(Ok(finish)) => {
                if finish.reason == "length" && answer.is_empty() && !reasoning.is_empty() {
                    self.model = Some((device, model));
                    self.fail(
                        r.id,
                        job,
                        ErrorCode::ModelError,
                        "the thinking budget ran out before an answer; raise `max_tokens` or switch thinking off",
                        Some("reasoning_exhausted"),
                    )?;
                    return Ok(false);
                }
                let result = json!({
                    "text": answer,
                    "reasoning": reasoning,
                    "finish_reason": finish.reason,
                    "usage": { "prompt_tokens": finish.prompt_tokens, "completion_tokens": finish.completion_tokens },
                });
                self.model = Some((device, model));
                let bytes = serde_json::to_vec(&result).unwrap_or_default();
                match write_output(&self.shm_dir, output, &bytes) {
                    Ok(written) => {
                        let mut out = output.clone();
                        out.len = written;
                        let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                        let id = self.id();
                        self.send(&Message::Result(RunResult {
                            id,
                            reply_to: r.id,
                            job: r.job,
                            outputs: BTreeMap::from([("text".to_string(), out)]),
                            metrics: Some(Metrics { elapsed_ms: Some(elapsed), peak_vram_mb: None }),
                            watermarked: None,
                            state: None,
                        }))?;
                    }
                    Err(m) => self.fail(r.id, job, ErrorCode::InvalidInput, m, None)?,
                }
                return Ok(false);
            }
        };
        if keep_model {
            self.model = Some((device, model));
        }
        self.fail(r.id, job, code, message, subcode)?;
        Ok(false)
    }
}

/// Accumulates and streams the text of one run, and watches for `cancel` and `shutdown`.
struct RunCtx<'a, W: Write> {
    w: &'a mut W,
    next_id: &'a mut u64,
    rx: &'a Receiver<Incoming>,
    pending: &'a mut VecDeque<Incoming>,
    job: String,
    req_id: u64,
    streaming: bool,
    seq: u64,
    answer: String,
    reasoning: String,
    buf: String,
    buf_channel: Option<PartialChannel>,
    last_flush: Instant,
    cancelled: bool,
    shutdown: bool,
    too_long: bool,
    io_failed: Option<std::io::Error>,
}

impl<W: Write> RunCtx<'_, W> {
    /// Returns `false` when the generation must stop.
    fn on_chunk(&mut self, chunk: Chunk<'_>) -> bool {
        loop {
            match self.rx.try_recv() {
                Ok(Incoming::Msg(Message::Cancel(c))) if c.job == self.job => self.cancelled = true,
                Ok(Incoming::Msg(Message::Shutdown(_)) | Incoming::End) => self.shutdown = true,
                Err(TryRecvError::Disconnected) => {
                    self.shutdown = true;
                    break;
                }
                Ok(Incoming::Msg(Message::Run(other))) => {
                    // One job at a time: refuse at once instead of queueing behind this run.
                    let id = *self.next_id;
                    *self.next_id = id.saturating_add(1);
                    let m = error_msg(id, other.id, Some(other.job), ErrorCode::Unsupported, "a job is already running (max_jobs 1)", None);
                    self.write(&m);
                }
                Ok(other) => self.pending.push_back(other),
                Err(TryRecvError::Empty) => break,
            }
        }
        match chunk {
            Chunk::Tick => {
                if !self.buf.is_empty() && self.last_flush.elapsed() >= FLUSH_EVERY {
                    self.flush();
                }
            }
            Chunk::Answer(t) => self.text(PartialChannel::Answer, t),
            Chunk::Reasoning(t) => self.text(PartialChannel::Reasoning, t),
        }
        !(self.cancelled || self.shutdown || self.too_long || self.io_failed.is_some())
    }

    fn text(&mut self, channel: PartialChannel, t: &str) {
        if self.answer.len() + self.reasoning.len() + t.len() > MAX_TEXT_BYTES {
            self.too_long = true;
            return;
        }
        match channel {
            PartialChannel::Answer => self.answer.push_str(t),
            PartialChannel::Reasoning => self.reasoning.push_str(t),
        }
        if !self.streaming {
            return;
        }
        if self.buf_channel.is_some_and(|c| c != channel) {
            self.flush();
        }
        self.buf_channel = Some(channel);
        self.buf.push_str(t);
        if self.last_flush.elapsed() >= FLUSH_EVERY {
            self.flush();
        }
    }

    fn flush(&mut self) {
        self.last_flush = Instant::now();
        let Some(channel) = self.buf_channel else { return };
        if self.buf.is_empty() {
            return;
        }
        // A partial holds at most 65 536 characters: split a long buffer on char boundaries.
        let text = std::mem::take(&mut self.buf);
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let mut cut = rest.len().min(65_536);
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            let (head, tail) = rest.split_at(cut);
            let id = *self.next_id;
            *self.next_id = id.saturating_add(1);
            let m = Message::Partial(Partial {
                id,
                reply_to: self.req_id,
                job: self.job.clone(),
                seq: self.seq,
                text: head.to_string(),
                channel: (channel == PartialChannel::Reasoning).then_some(channel),
            });
            self.seq += 1;
            self.write(&m);
            rest = tail;
        }
    }

    fn write(&mut self, m: &Message) {
        if self.io_failed.is_some() {
            return;
        }
        if let Err(e) = write_message(self.w, m) {
            self.io_failed = Some(match e {
                ProtocolError::Io(e) => e,
                other => std::io::Error::other(other.to_string()),
            });
        }
    }
}

/// Builds the chat request from the prompt buffer and the run parameters; returns it with the
/// time limit.
fn build_request(dir: &Path, input: &Buffer, r: &Run) -> Result<(Value, Duration), String> {
    if input.len > MAX_INPUT_BYTES {
        return Err("`prompt` is over 8 MiB".into());
    }
    let bytes = read_segment(dir, input)?;
    let prompt: Value = serde_json::from_slice(&bytes).map_err(|e| format!("`prompt` is not JSON: {e}"))?;
    let messages = prompt.get("messages").and_then(Value::as_array).ok_or("`prompt.messages` must be an array")?;
    if messages.is_empty() || messages.len() > MAX_MESSAGES {
        return Err(format!("`prompt.messages` needs 1..={MAX_MESSAGES} entries"));
    }
    for m in messages {
        let role = m.get("role").and_then(Value::as_str);
        if !matches!(role, Some("system" | "user" | "assistant")) || !m.get("content").is_some_and(Value::is_string) {
            return Err("every message needs a `role` (system, user, assistant) and a string `content`".into());
        }
    }
    let p = &r.params;
    let max_tokens = match p.get("max_tokens") {
        None => 1024,
        Some(v) => v.as_u64().filter(|n| (1..=262_144).contains(n)).ok_or("`max_tokens` must be 1..=262144")?,
    };
    let temperature = match p.get("temperature") {
        None => 0.0,
        Some(v) => v.as_f64().filter(|t| (0.0..=2.0).contains(t)).ok_or("`temperature` must be 0..=2")?,
    };
    let timeout_s = match p.get("timeout_s") {
        None => 3600,
        Some(v) => v.as_u64().filter(|n| (1..=86_400).contains(n)).ok_or("`timeout_s` must be 1..=86400")?,
    };
    let mut body = json!({
        "model": "cfa4",
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
        "max_tokens": max_tokens,
        "temperature": temperature,
    });
    if let Some(seed) = r.seed {
        body["seed"] = json!(seed);
    }
    if let Some(v) = p.get("thinking") {
        let on = v.as_bool().ok_or("`thinking` must be a boolean")?;
        body["chat_template_kwargs"] = json!({ "enable_thinking": on });
    }
    Ok((body, Duration::from_secs(timeout_s)))
}

fn segment(dir: &Path, b: &Buffer) -> Result<PathBuf, String> {
    let name = b.shm.strip_prefix('/').filter(|n| !n.contains('/') && !n.is_empty()).ok_or("bad shared-memory name")?;
    Ok(dir.join(name))
}

fn read_segment(dir: &Path, b: &Buffer) -> Result<Vec<u8>, String> {
    let mut f = OpenOptions::new().read(true).open(segment(dir, b)?).map_err(|e| format!("cannot open the prompt segment: {e}"))?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    if b.offset.checked_add(b.len).is_none_or(|end| end > size) {
        return Err("the prompt buffer lies outside its segment".into());
    }
    f.seek(SeekFrom::Start(b.offset)).map_err(|e| e.to_string())?;
    let mut bytes = vec![0u8; usize::try_from(b.len).map_err(|e| e.to_string())?];
    f.read_exact(&mut bytes).map_err(|e| format!("cannot read the prompt segment: {e}"))?;
    Ok(bytes)
}

fn write_output(dir: &Path, b: &Buffer, json: &[u8]) -> Result<u64, String> {
    let n = u64::try_from(json.len()).map_err(|e| e.to_string())?;
    if n > b.len || n > MAX_OUTPUT_BYTES {
        return Err(format!("the result ({n} bytes) does not fit the output buffer ({} bytes)", b.len));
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
