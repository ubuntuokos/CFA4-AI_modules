//! The ComfyUI adapter worker (CFA4-COMFYUI-001 CU-F3): the CFA4 AI worker protocol on one side,
//! the managed ComfyUI's loopback HTTP and WebSocket on the other (ADR-0008 11).
//!
//! * `caps.impls`: [`WORKFLOW_IMPL`] and one capability per node of `/object_info` ([`node_impl`]).
//!   Only [`WORKFLOW_IMPL`] can run.
//! * `run.params`: `workflow` (ComfyUI API format) and optional `files`, a map of input name to
//!   absolute path. Data is passed by file reference only: `run.inputs` stays empty and the named
//!   files are copied into ComfyUI's input directory for the run.
//! * `run.outputs.info`: a `json` buffer; the worker writes `{"files":["/abs/path", …]}`.
//! * `error.code`: `oom`, `invalid_input`, `model_error`, `crash`, `cancelled`, `unsupported`.
//!
//! One job at a time.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod comfy;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use cfa4_ai_protocol::{
    Buffer, BufferKind, Caps, Device, ErrorCode, ErrorMessage, Feature, Limits, Loaded, MIN_PROTOCOL_VERSION, Message, MessageReader, Metrics,
    PROTOCOL_VERSION, Progress, ProtocolError, Residency, Run, RunResult, Stats, WorkerInfo, negotiate, validate, write_message,
};
use serde_json::{Value, json};

use crate::comfy::{Comfy, Down, Event};

/// The implementation that runs a workflow.
pub const WORKFLOW_IMPL: &str = "comfy-workflow";
/// Most node capabilities reported.
const MAX_NODES: usize = 10_000;
const MAX_FILES: usize = 1_000;
const MAX_INPUT_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_INFO_BYTES: u64 = 1024 * 1024;
const POLL: Duration = Duration::from_millis(100);
/// How often a silent ComfyUI is asked whether it is still there.
const PING: Duration = Duration::from_secs(15);

/// Where the managed ComfyUI keeps the files of a run.
#[derive(Debug, Clone)]
pub struct Dirs {
    pub input: PathBuf,
    pub output: PathBuf,
    /// Where POSIX shared-memory segments appear.
    pub shm: PathBuf,
}

/// The capability id of a node class: `comfy-` and the class in the protocol's id alphabet.
pub fn node_impl(class: &str) -> String {
    let mut out = String::from("comfy-");
    for c in class.chars() {
        if out.len() >= 64 {
            break;
        }
        match c {
            c if c.is_ascii_alphanumeric() => out.push(c.to_ascii_lowercase()),
            _ if out.ends_with('-') => {}
            _ => out.push('-'),
        }
    }
    out
}

/// Capability id to node class. Classes that map to the same id get a number.
fn node_impls(object_info: &Value) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(classes) = object_info.as_object() else { return map };
    let sorted: BTreeSet<&String> = classes.keys().collect();
    for class in sorted.into_iter().take(MAX_NODES) {
        let base = node_impl(class);
        let mut id = base.clone();
        let mut n = 2u32;
        while id == WORKFLOW_IMPL || map.contains_key(&id) {
            let suffix = format!("-{n}");
            id = format!("{}{suffix}", base.get(..64usize.saturating_sub(suffix.len())).unwrap_or(&base));
            n = n.saturating_add(1);
        }
        map.insert(id, class.clone());
    }
    map
}

/// A job failure: protocol code and message.
struct Failure(ErrorCode, String);

impl From<Down> for Failure {
    fn from(d: Down) -> Self {
        Failure(ErrorCode::Crash, format!("ComfyUI is not answering: {}", d.0))
    }
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure(ErrorCode::InvalidInput, message.into())
}

/// The code of an execution error ComfyUI reports.
fn execution_code(data: &Value) -> ErrorCode {
    let text = |k: &str| data.get(k).and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
    let all = format!("{} {}", text("exception_type"), text("exception_message"));
    if all.contains("outofmemory") || all.contains("out of memory") { ErrorCode::Oom } else { ErrorCode::ModelError }
}

/// A plain file name: no directory part, no hidden or relative name.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && !name.starts_with('.') && !name.contains(['/', '\\', '\0'])
}

/// Files this run put into ComfyUI's input directory; dropping removes them.
struct Staged(Vec<PathBuf>);

impl Drop for Staged {
    fn drop(&mut self) {
        for f in &self.0 {
            let _ = fs::remove_file(f);
        }
    }
}

fn stage(files: Option<&Value>, input: &Path) -> Result<Staged, Failure> {
    let mut staged = Staged(Vec::new());
    let Some(files) = files else { return Ok(staged) };
    let files = files.as_object().filter(|f| f.len() <= MAX_FILES).ok_or_else(|| invalid("`files` must map names to paths"))?;
    for (name, source) in files {
        let source = source.as_str().map(Path::new).filter(|p| p.is_absolute()).ok_or_else(|| invalid("`files` paths must be absolute"))?;
        if !plain_name(name) {
            return Err(invalid(format!("`{name}` is not a plain file name")));
        }
        let meta = fs::metadata(source).map_err(|e| invalid(format!("cannot read `{name}`: {e}")))?;
        if !meta.is_file() || meta.len() > MAX_INPUT_BYTES {
            return Err(invalid(format!("`{name}` is not a file of an accepted size")));
        }
        fs::create_dir_all(input).map_err(|e| invalid(e.to_string()))?;
        let target = input.join(name);
        // Never overwrites: a name that is taken is refused.
        let mut to = fs::OpenOptions::new().write(true).create_new(true).open(&target).map_err(|e| invalid(format!("cannot place `{name}`: {e}")))?;
        staged.0.push(target);
        let mut from = fs::File::open(source).map_err(|e| invalid(e.to_string()))?;
        std::io::copy(&mut from, &mut to).map_err(|e| invalid(e.to_string()))?;
    }
    Ok(staged)
}

/// The saved files of a finished prompt, each checked to lie inside the output directory.
fn output_files(outputs: &Value, output: &Path) -> Result<Vec<String>, Failure> {
    let bad = || Failure(ErrorCode::ModelError, "ComfyUI named an output file that cannot be accepted".into());
    let mut found = Vec::new();
    let nodes = outputs.as_object().ok_or_else(bad)?;
    let items = nodes.values().filter_map(Value::as_object).flat_map(|kinds| kinds.values()).filter_map(Value::as_array).flatten();
    for item in items {
        let Some(name) = item.get("filename").and_then(Value::as_str) else { continue };
        // Previews (`temp`) are not results.
        if item.get("type").and_then(Value::as_str) != Some("output") {
            continue;
        }
        let sub = Path::new(item.get("subfolder").and_then(Value::as_str).unwrap_or_default());
        if !plain_name(name) || !sub.components().all(|c| matches!(c, Component::Normal(_))) || found.len() >= MAX_FILES {
            return Err(bad());
        }
        let path = output.join(sub).join(name);
        let real = path.canonicalize().map_err(|_| bad())?;
        if !real.is_file() || !real.starts_with(output.canonicalize().map_err(|_| bad())?) {
            return Err(bad());
        }
        found.push(path.to_str().ok_or_else(bad)?.to_owned());
    }
    Ok(found)
}

fn write_info(shm: &Path, b: &Buffer, data: &[u8]) -> Result<u64, Failure> {
    let name = b.shm.strip_prefix('/').filter(|n| !n.contains('/') && !n.is_empty()).ok_or_else(|| invalid("bad shared-memory name"))?;
    let n = data.len() as u64;
    if b.kind != BufferKind::Json || n > b.len || n > MAX_INFO_BYTES {
        return Err(invalid("`info` must be a json buffer large enough for the file list"));
    }
    let mut f = fs::OpenOptions::new().write(true).open(shm.join(name)).map_err(|e| invalid(format!("cannot open `info`: {e}")))?;
    let size = f.metadata().map_err(|e| invalid(e.to_string()))?.len();
    if !b.fits(size) {
        return Err(invalid("`info` lies outside its segment"));
    }
    f.seek(SeekFrom::Start(b.offset)).and_then(|_| f.write_all(data)).map_err(|e| invalid(e.to_string()))?;
    Ok(n)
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

type Inbox = Receiver<Result<Message, ProtocolError>>;

struct Session<W> {
    comfy: Comfy,
    dirs: Dirs,
    writer: W,
    inbox: Inbox,
    next_id: u64,
    prompts: u64,
    loaded: bool,
    nodes: BTreeMap<String, String>,
    stop: bool,
}

impl<W: Write> Session<W> {
    fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn send(&mut self, m: &Message) -> Result<(), ServeError> {
        write_message(&mut self.writer, m)?;
        self.writer.flush().map_err(ServeError::Io)
    }

    fn error(&mut self, reply_to: u64, job: Option<String>, code: ErrorCode, message: impl Into<String>) -> Result<(), ServeError> {
        let message: String = message.into().chars().take(2000).collect();
        let m = Message::Error(ErrorMessage { id: self.id(), reply_to: Some(reply_to), job, code, message, retryable: None, subcode: None });
        self.send(&m)
    }

    fn stats(&mut self, reply_to: u64) -> Result<(), ServeError> {
        let loaded = if self.loaded { vec![Residency { implementation: WORKFLOW_IMPL.into(), device: Device::Gpu(0), vram_mb: 0 }] } else { Vec::new() };
        let m = Message::Stats(Stats { id: self.id(), reply_to: Some(reply_to), loaded, rss_mb: None });
        self.send(&m)
    }

    fn handle(&mut self, msg: Message) -> Result<(), ServeError> {
        match msg {
            Message::Hello(h) => {
                let Some(protocol) = negotiate(h.protocol, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION) else {
                    return self.error(h.id, None, ErrorCode::Protocol, "no common protocol version");
                };
                self.nodes = match self.comfy.get("/object_info") {
                    Ok(info) => node_impls(&info),
                    Err(d) => {
                        let f = Failure::from(d);
                        return self.error(h.id, None, f.0, f.1);
                    }
                };
                let mut impls = vec![WORKFLOW_IMPL.to_owned()];
                impls.extend(self.nodes.keys().cloned());
                let features = (protocol >= 2).then(|| vec![Feature::Cancel, Feature::Progress]);
                let caps = Message::Caps(Caps {
                    id: self.id(),
                    reply_to: h.id,
                    protocol,
                    worker: WorkerInfo {
                        name: "cfa4-comfy-adapter".into(),
                        version: env!("CARGO_PKG_VERSION").into(),
                        license: Some("GPL-3.0-or-later".into()),
                    },
                    impls,
                    limits: Limits { max_jobs: 1, max_buffer_bytes: Some(MAX_INFO_BYTES) },
                    devices: None,
                    features,
                });
                self.send(&caps)
            }
            Message::Load(l) => {
                if l.implementation != WORKFLOW_IMPL && !self.nodes.contains_key(&l.implementation) {
                    return self.error(l.id, None, ErrorCode::Unsupported, format!("`{}` is not offered", l.implementation));
                }
                // The device is fixed when ComfyUI starts; loading only checks that it answers.
                if let Err(d) = self.comfy.get("/system_stats") {
                    let f = Failure::from(d);
                    return self.error(l.id, None, f.0, f.1);
                }
                self.loaded = true;
                let m = Message::Loaded(Loaded { id: self.id(), reply_to: l.id, implementation: l.implementation, vram_mb: 0 });
                self.send(&m)
            }
            Message::Unload(u) => {
                if let Err(d) = self.comfy.post("/free", &json!({"unload_models": true, "free_memory": true})) {
                    let f = Failure::from(d);
                    return self.error(u.id, None, f.0, f.1);
                }
                self.loaded = false;
                self.stats(u.id)
            }
            Message::Run(r) => self.run(r),
            // Nothing is running, so there is nothing to cancel.
            Message::Cancel(c) => self.error(c.id, Some(c.job), ErrorCode::InvalidInput, "no such job is running"),
            Message::Shutdown(_) => {
                self.stop = true;
                Ok(())
            }
            other => {
                let (id, kind) = (other.id(), other.kind());
                self.error(id, None, ErrorCode::Protocol, format!("unexpected `{kind}` from the host"))
            }
        }
    }

    fn run(&mut self, r: Run) -> Result<(), ServeError> {
        let started = Instant::now();
        match self.execute(&r)? {
            Ok(mut info) => {
                info.1.len = info.0;
                let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                let m = Message::Result(RunResult {
                    id: self.id(),
                    reply_to: r.id,
                    job: r.job,
                    outputs: BTreeMap::from([("info".to_owned(), info.1)]),
                    metrics: Some(Metrics { elapsed_ms: Some(elapsed), peak_vram_mb: None }),
                    watermarked: None,
                    state: None,
                });
                self.send(&m)
            }
            Err(Failure(code, message)) => self.error(r.id, Some(r.job), code, message),
        }
    }

    /// The outer error ends the session, the inner one only the job.
    fn execute(&mut self, r: &Run) -> Result<Result<(u64, Buffer), Failure>, ServeError> {
        let prepared = (|| {
            if r.implementation != WORKFLOW_IMPL {
                return Err(Failure(ErrorCode::Unsupported, format!("only `{WORKFLOW_IMPL}` can run")));
            }
            if !self.loaded {
                return Err(Failure(ErrorCode::Unsupported, format!("`{WORKFLOW_IMPL}` is not loaded")));
            }
            if !r.inputs.is_empty() {
                return Err(invalid("data is passed by file reference (`params.files`), not in buffers"));
            }
            let info = r.outputs.get("info").ok_or_else(|| invalid("needs the `info` output"))?;
            let workflow = r.params.get("workflow").filter(|w| w.as_object().is_some_and(|o| !o.is_empty()));
            let workflow = workflow.ok_or_else(|| invalid("`workflow` must be an API-format object"))?;
            let staged = stage(r.params.get("files"), &self.dirs.input)?;
            self.prompts = self.prompts.saturating_add(1);
            let client = format!("cfa4-{}-{}", std::process::id(), self.prompts);
            // The socket is open before the prompt is queued, so no event is missed.
            let events = self.comfy.events(&client, POLL)?;
            let (status, answer) = self.comfy.post("/prompt", &json!({"prompt": workflow, "client_id": client}))?;
            if status == 400 {
                return Err(invalid(format!("ComfyUI refused the workflow: {answer}")));
            }
            let prompt = answer.get("prompt_id").and_then(Value::as_str).filter(|p| status == 200 && p.len() <= 128);
            let prompt = prompt.ok_or_else(|| Failure(ErrorCode::Crash, format!("ComfyUI did not queue the workflow (HTTP {status})")))?;
            Ok((info.clone(), workflow.clone(), prompt.to_owned(), events, staged))
        })();
        let (info, workflow, prompt, mut events, _staged) = match prepared {
            Ok(p) => p,
            Err(f) => return Ok(Err(f)),
        };
        let mut last_event = Instant::now();
        loop {
            // The host first: a cancel must not wait for ComfyUI.
            loop {
                match self.inbox.try_recv() {
                    Ok(Ok(Message::Cancel(c))) if c.job == r.job => {
                        self.interrupt(&prompt);
                        return Ok(Err(Failure(ErrorCode::Cancelled, "cancelled by the host".into())));
                    }
                    Ok(Ok(Message::Shutdown(_))) | Err(TryRecvError::Disconnected) => {
                        self.interrupt(&prompt);
                        self.stop = true;
                        return Ok(Err(Failure(ErrorCode::Cancelled, "the worker is shutting down".into())));
                    }
                    Ok(Ok(Message::Run(other))) => self.error(other.id, Some(other.job), ErrorCode::InvalidInput, "one job at a time")?,
                    Ok(Ok(other)) => self.error(other.id(), None, ErrorCode::Protocol, format!("`{}` during a run", other.kind()))?,
                    Ok(Err(e)) => return Err(e.into()),
                    Err(TryRecvError::Empty) => break,
                }
            }
            let event = match events.read() {
                Ok(e) => e,
                Err(d) => return Ok(Err(d.into())),
            };
            let mut finished = false;
            if let Event::Json(event) = event {
                let data = event.get("data").unwrap_or(&Value::Null);
                if data.get("prompt_id").and_then(Value::as_str) == Some(&prompt) {
                    last_event = Instant::now();
                    match event.get("type").and_then(Value::as_str) {
                        Some("progress") => self.progress(r, data, &workflow)?,
                        Some("execution_success") => finished = true,
                        Some("execution_error") => {
                            let text = data.get("exception_message").and_then(Value::as_str).unwrap_or("execution failed");
                            return Ok(Err(Failure(execution_code(data), text.to_owned())));
                        }
                        Some("execution_interrupted") => return Ok(Err(Failure(ErrorCode::Cancelled, "ComfyUI was interrupted".into()))),
                        _ => {}
                    }
                }
            }
            if !finished && last_event.elapsed() >= PING {
                last_event = Instant::now();
                // Also catches a finish whose event was lost.
                match self.comfy.get(&format!("/history/{}", path_segment(&prompt))) {
                    Ok(h) => finished = h.get(&prompt).is_some(),
                    Err(d) => return Ok(Err(d.into())),
                }
            }
            if finished {
                return Ok(self.collect(&prompt, &info));
            }
        }
    }

    fn collect(&self, prompt: &str, info: &Buffer) -> Result<(u64, Buffer), Failure> {
        let history = self.comfy.get(&format!("/history/{}", path_segment(prompt)))?;
        let entry = history.get(prompt).ok_or_else(|| Failure(ErrorCode::ModelError, "ComfyUI has no record of the finished run".into()))?;
        if entry.pointer("/status/status_str").and_then(Value::as_str) == Some("error") {
            return Err(Failure(ErrorCode::ModelError, "the workflow failed".into()));
        }
        let files = output_files(entry.get("outputs").unwrap_or(&Value::Null), &self.dirs.output)?;
        let n = write_info(&self.dirs.shm, info, json!({"files": files}).to_string().as_bytes())?;
        Ok((n, info.clone()))
    }

    fn progress(&mut self, r: &Run, data: &Value, workflow: &Value) -> Result<(), ServeError> {
        let number = |k: &str| data.get(k).and_then(Value::as_f64).filter(|n| n.is_finite() && (0.0..=1e15).contains(n));
        let (Some(done), Some(total)) = (number("value"), number("max").filter(|m| *m >= 1.0)) else { return Ok(()) };
        let node = data.get("node").and_then(Value::as_str);
        let stage = node.and_then(|n| workflow.get(n)?.get("class_type")?.as_str()).map(|s| s.chars().take(64).collect());
        let m = Message::Progress(Progress { id: self.id(), reply_to: r.id, job: r.job.clone(), done: done as u64, total: total as u64, stage });
        self.send(&m)
    }

    /// `/interrupt` is `cancel`; a prompt still waiting is taken off the queue.
    fn interrupt(&self, prompt: &str) {
        // Best effort: if ComfyUI is gone there is nothing left to stop.
        let _ = self.comfy.post("/queue", &json!({"delete": [prompt]}));
        let _ = self.comfy.post("/interrupt", &json!({"prompt_id": prompt}));
    }
}

/// Keeps a value from ComfyUI from changing the request path.
fn path_segment(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

/// Serves one host connection until `shutdown`, end of input, or a protocol failure.
///
/// # Errors
/// A transport or framing failure; job failures are answered with `error` messages instead.
pub fn serve<R: BufRead + Send + 'static, W: Write>(reader: R, writer: W, comfy: Comfy, dirs: Dirs) -> Result<(), ServeError> {
    let (tx, inbox) = mpsc::channel();
    // The host is read on its own thread, so that `cancel` arrives during a run.
    thread::spawn(move || {
        let mut reader = MessageReader::new(reader);
        loop {
            let next = reader.next_message();
            let end = !matches!(next, Ok(Some(_)));
            if let Some(item) = next.transpose()
                && tx.send(item).is_err()
            {
                return;
            }
            if end {
                return;
            }
        }
    });
    let mut s = Session { comfy, dirs, writer, inbox, next_id: 1, prompts: 0, loaded: false, nodes: BTreeMap::new(), stop: false };
    while !s.stop {
        let Ok(next) = s.inbox.recv() else { break };
        let msg = next?;
        if let Err(e) = validate(&msg) {
            s.error(msg.id(), None, ErrorCode::Protocol, e.to_string())?;
            continue;
        }
        s.handle(msg)?;
    }
    Ok(())
}
