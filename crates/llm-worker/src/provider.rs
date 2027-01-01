//! The llama.cpp runtime provider (CFA4-MODEL-RUNTIME-MANAGER-001 MR-04): the existing confined
//! `cfa4-llm-worker` behind [`RuntimeProviderFactory`] and [`InferenceRuntime`].
//!
//! The host side of the `cfa4-ai-protocol` v5 lives here: it starts the worker process with a
//! minimal environment (`CFA4_AI_SOCKET`, `CFA4_LLAMA_SERVER`, `XDG_RUNTIME_DIR`), accepts its
//! Unix socket connection, and drives `hello`/`load`/`run`/`cancel`/`unload`/`shutdown`.
//! Prompt and answer travel through private shared-memory segments (0600 files in `/dev/shm`,
//! removed when the job is done). Nothing is downloaded; the engine binary is the user's own
//! absolute path. The engine is still confined by the worker (`ProcessKind::LlmEngine`, strict).

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{BufReader, BufWriter, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use cfa4_ai_protocol::{
    Buffer, BufferKind, Cancel, Device, ErrorCode, Hello, Load, MAX_GPU_INDEX, MIN_PROTOCOL_VERSION, Message, MessageReader, PROTOCOL_VERSION, PartialChannel,
    PixelFormat, Run, Shutdown, Tier, Unload, VersionRange, write_message,
};
use cfa4_ai_runtime_api::{
    BackendKind, DeviceDescriptor, DeviceId, DevicePreference, FinishReason, InferenceChunk, InferenceInput, InferenceOutput, InferenceRequest,
    InferenceResponse, InferenceStream, InferenceTask, InferenceUsage, ModelId, ModelManifest, ModelState, ModelStatus, ProviderProbe, RuntimeConfig,
    RuntimeError, RuntimeHealth, RuntimeMetrics, RuntimeProviderFactory, RuntimeState, RuntimeVersion,
};
use cfa4_runtime_supervisor::{ChildSpec, ManagedChild};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::IMPL_ID;

/// Default size of the answer buffer in shared memory (bytes).
pub const DEFAULT_OUTPUT_BYTES: u64 = 16 << 20;
/// Largest answer buffer accepted from a configuration.
pub const MAX_OUTPUT_BYTES: u64 = 64 << 20;
/// Longest prompt accepted (bytes).
pub const MAX_PROMPT_BYTES: usize = 8 << 20;
/// How long the worker may take to connect and answer `hello`.
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Default job deadline when the request names none (the worker's own default is 3600 s).
const DEFAULT_DEADLINE: Duration = Duration::from_secs(3600);

fn adapter_version() -> RuntimeVersion {
    RuntimeVersion {
        cfa4_adapter_version: env!("CARGO_PKG_VERSION").to_owned(),
        upstream_magnitude_revision: "llama.cpp (llama-server, user-installed)".to_owned(),
        engine_abi: None,
        build_profile: "cfa4-llm-worker v5".to_owned(),
    }
}

/// How to start the provider. Every path is absolute; nothing is searched on `PATH`.
#[derive(Debug, Clone)]
pub struct LlamaCppConfig {
    /// The `cfa4-llm-worker` binary.
    pub worker_exe: PathBuf,
    /// The user's `llama-server` binary (passed as `CFA4_LLAMA_SERVER`).
    pub llama_server: PathBuf,
    /// Shared-memory directory (normally `/dev/shm`; tests use a private one).
    pub shm_dir: PathBuf,
    /// Private runtime directory (`XDG_RUNTIME_DIR` of the worker: its socket and engine files go below).
    pub runtime_dir: PathBuf,
    /// CPU threads for the engine (the host's reservation).
    pub threads: u32,
    /// Context size in tokens.
    pub context: u32,
    /// Size of the answer buffer in shared memory.
    pub output_bytes: u64,
    /// How long the worker may take to connect after it was started.
    pub connect_timeout: Duration,
    /// The Vulkan engine the worker uses for a GPU, asked for the list of cards. `None`: CPU only.
    pub gpu_engine: Option<PathBuf>,
}

impl LlamaCppConfig {
    /// A configuration with the standard paths and values. The binaries are checked by [`validate`](Self::validate).
    #[must_use]
    pub fn new(worker_exe: impl Into<PathBuf>, llama_server: impl Into<PathBuf>, runtime_dir: impl Into<PathBuf>) -> Self {
        Self {
            worker_exe: worker_exe.into(),
            llama_server: llama_server.into(),
            shm_dir: PathBuf::from("/dev/shm"),
            runtime_dir: runtime_dir.into(),
            threads: 4,
            context: 8192,
            output_bytes: DEFAULT_OUTPUT_BYTES,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            gpu_engine: None,
        }
    }

    /// The shared-memory directory (tests use a private one).
    #[must_use]
    pub fn with_shm_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.shm_dir = dir.into();
        self
    }

    /// The engine whose GPUs are listed (the one the worker starts for a GPU load).
    #[must_use]
    pub fn with_gpu_engine(mut self, engine: Option<PathBuf>) -> Self {
        self.gpu_engine = engine;
        self
    }

    /// Checks every setting. The error is a plain reason, never a panic.
    pub fn validate(&self) -> Result<(), String> {
        for (what, p) in [("worker", &self.worker_exe), ("llama-server", &self.llama_server)] {
            if !p.is_absolute() {
                return Err(format!("the {what} path must be absolute"));
            }
        }
        if !self.worker_exe.is_file() {
            return Err(format!("the worker binary {} is not a file", self.worker_exe.display()));
        }
        if !self.llama_server.is_file() {
            return Err(format!("the llama-server binary {} is not a file", self.llama_server.display()));
        }
        if !self.shm_dir.is_dir() {
            return Err(format!("the shared-memory directory {} is not a directory", self.shm_dir.display()));
        }
        if !self.runtime_dir.is_absolute() {
            return Err("the runtime directory must be absolute".to_owned());
        }
        if !(1..=512).contains(&self.threads) {
            return Err("threads must be 1..=512".to_owned());
        }
        if !(256..=1 << 20).contains(&self.context) {
            return Err("context must be 256..=1048576".to_owned());
        }
        if self.output_bytes == 0 || self.output_bytes > MAX_OUTPUT_BYTES {
            return Err(format!("output_bytes must be 1..={MAX_OUTPUT_BYTES}"));
        }
        if self.connect_timeout.is_zero() {
            return Err("the connect timeout must be non-zero".to_owned());
        }
        Ok(())
    }
}

fn transport(e: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::EngineCrashed(format!("llama.cpp worker transport: {e}"))
}

fn api_error(code: ErrorCode, message: &str, subcode: Option<&str>) -> RuntimeError {
    match code {
        ErrorCode::Oom => RuntimeError::ResourceRejected(message.to_owned()),
        ErrorCode::InvalidInput => RuntimeError::InvalidRequest(message.to_owned()),
        ErrorCode::ModelMissing => RuntimeError::ModelIntegrity(message.to_owned()),
        ErrorCode::Unsupported => RuntimeError::ModelIncompatible(message.to_owned()),
        ErrorCode::Cancelled => RuntimeError::Cancelled,
        ErrorCode::StateStale => RuntimeError::InvalidRequest(message.to_owned()),
        ErrorCode::Crash => RuntimeError::EngineCrashed(message.to_owned()),
        ErrorCode::ModelError if subcode == Some("timeout") => RuntimeError::Timeout,
        ErrorCode::ModelError => RuntimeError::EngineCrashed(message.to_owned()),
        ErrorCode::Protocol => RuntimeError::Internal(message.to_owned()),
    }
}

/// Shared-memory segments of one job; removed when this value is dropped.
struct Segments {
    dir: PathBuf,
    names: Vec<String>,
}

static SEGMENT_COUNTER: AtomicU64 = AtomicU64::new(0);

impl Segments {
    fn new(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf(), names: Vec::new() }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn next_name(id: &mut dyn FnMut() -> u64) -> String {
        format!("cfa4-ai-{}-{:x}", std::process::id(), id())
    }

    /// Create a segment that holds `bytes`, zero-padded to `total` bytes to at least `content.len()`.
    fn create(&mut self, content: &[u8], total: usize) -> Result<String, RuntimeError> {
        let name = Self::next_name(&mut || SEGMENT_COUNTER.fetch_add(1, Ordering::Relaxed));
        let path = self.path(&name);
        let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).map_err(transport)?;
        f.write_all(content).map_err(transport)?;
        let len = total.max(content.len()) as u64;
        f.set_len(len).map_err(transport)?;
        self.names.push(name.clone());
        Ok(format!("/{name}"))
    }

    fn read(&self, shm: &str, len: usize) -> Result<Vec<u8>, RuntimeError> {
        let name = shm
            .strip_prefix('/')
            .filter(|n| self.names.iter().any(|m| m == n))
            .ok_or_else(|| transport("the worker named a segment the host did not create"))?;
        let out = fs::read(self.path(name)).map_err(transport)?;
        out.get(..len).map(<[u8]>::to_vec).ok_or_else(|| transport("the worker's output is longer than its request"))
    }
}

impl Drop for Segments {
    fn drop(&mut self) {
        for n in &self.names {
            let _ = fs::remove_file(self.path(n));
        }
    }
}

fn private_dir(base: &Path) -> Result<PathBuf, RuntimeError> {
    fs::create_dir_all(base).map_err(transport)?;
    let dir = base.join(format!(
        "cfa4-llm-{}-{:x}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    ));
    fs::DirBuilder::new().mode(0o700).create(&dir).map_err(transport)?;
    Ok(dir)
}

/// One live connection to a `cfa4-llm-worker` child process.
struct Connection {
    child: ManagedChild,
    reader: MessageReader<BufReader<UnixStream>>,
    writer: Arc<Mutex<BufWriter<UnixStream>>>,
    ids: Arc<AtomicU64>,
    socket_dir: PathBuf,
}

impl Connection {
    fn start(config: &LlamaCppConfig) -> Result<Self, RuntimeError> {
        let socket_dir = private_dir(&config.runtime_dir)?;
        let socket = socket_dir.join("worker.sock");
        let listener = UnixListener::bind(&socket).map_err(transport)?;
        listener.set_nonblocking(true).map_err(transport)?;
        // The shared managed-child case: cleared environment, own process group, bounded stop.
        let spec = ChildSpec {
            binary: config.worker_exe.clone(),
            args: Vec::new(),
            env: vec![
                ("CFA4_AI_SOCKET".into(), socket.clone().into_os_string()),
                ("CFA4_LLAMA_SERVER".into(), config.llama_server.clone().into_os_string()),
                ("XDG_RUNTIME_DIR".into(), config.runtime_dir.clone().into_os_string()),
                ("CFA4_LLM_THREADS".into(), config.threads.to_string().into()),
                ("CFA4_LLM_CONTEXT".into(), config.context.to_string().into()),
            ],
            shutdown_timeout: Duration::from_secs(3),
        };
        let mut child =
            ManagedChild::spawn(&spec).map_err(|e| RuntimeError::StartupFailed(format!("cannot start the llm worker {}: {e}", config.worker_exe.display())))?;
        let started = Instant::now();
        let stream = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if let Ok(Some(status)) = child.exit_status() {
                        let _ = fs::remove_dir_all(&socket_dir);
                        return Err(RuntimeError::StartupFailed(format!("the llm worker exited at start ({status})")));
                    }
                    if started.elapsed() > config.connect_timeout {
                        child.kill_and_reap();
                        let _ = fs::remove_dir_all(&socket_dir);
                        return Err(RuntimeError::StartupFailed("the llm worker did not connect in time".to_owned()));
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(e) => {
                    child.kill_and_reap();
                    let _ = fs::remove_dir_all(&socket_dir);
                    return Err(transport(e));
                }
            }
        };
        if let Err(e) = stream.set_nonblocking(false) {
            child.kill_and_reap();
            let _ = fs::remove_dir_all(&socket_dir);
            return Err(transport(e));
        }
        let read_stream = match stream.try_clone() {
            Ok(s) => s,
            Err(e) => {
                child.kill_and_reap();
                let _ = fs::remove_dir_all(&socket_dir);
                return Err(transport(e));
            }
        };
        let ids = Arc::new(AtomicU64::new(0));
        let mut conn = Self {
            child,
            reader: MessageReader::new(BufReader::new(read_stream)),
            writer: Arc::new(Mutex::new(BufWriter::new(stream))),
            ids: ids.clone(),
            socket_dir,
        };
        // hello / caps: the handshake names the protocol and the implementation.
        let hello_id = conn.next_id();
        conn.send(&Message::Hello(Hello {
            id: hello_id,
            protocol: VersionRange { min: MIN_PROTOCOL_VERSION, max: PROTOCOL_VERSION },
            host: format!("cfa4-ai-runtime-api {}", env!("CARGO_PKG_VERSION")),
        }))?;
        match conn.next()? {
            Message::Caps(c) if c.impls.iter().any(|i| i == IMPL_ID) && c.protocol <= PROTOCOL_VERSION => Ok(conn),
            Message::Caps(_) => Err(RuntimeError::AdapterIncompatible(format!("the worker does not offer `{IMPL_ID}`"))),
            Message::Error(e) => Err(api_error(e.code, &e.message, e.subcode.as_deref())),
            other => Err(transport(format!("unexpected `{}` during the handshake", other.kind()))),
        }
    }

    fn next_id(&self) -> u64 {
        self.ids.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn send(&mut self, msg: &Message) -> Result<(), RuntimeError> {
        let mut w = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        write_message(&mut *w, msg).map_err(transport)?;
        w.flush().map_err(transport)
    }

    fn next(&mut self) -> Result<Message, RuntimeError> {
        match self.reader.next_message() {
            Ok(Some(m)) => Ok(m),
            Ok(None) => Err(RuntimeError::EngineCrashed("the llm worker closed the connection".to_owned())),
            Err(e) => Err(transport(e)),
        }
    }

    /// Send `cancel` for a job from another thread while the run loop reads.
    fn cancel_from_thread(writer: &Arc<Mutex<BufWriter<UnixStream>>>, ids: &Arc<AtomicU64>, job: &str) {
        let id = ids.fetch_add(1, Ordering::SeqCst) + 1;
        let mut w = writer.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = write_message(&mut *w, &Message::Cancel(Cancel { id, job: job.to_owned() }));
        let _ = w.flush();
    }

    /// Orderly stop: `shutdown`, then the managed child's bounded stop; the socket directory is removed.
    fn shutdown(&mut self) {
        let id = self.next_id();
        let _ = self.send(&Message::Shutdown(Shutdown { id }));
        // Bounded stop: wait for a clean exit, then kill; the socket directory is removed.
        let _ = self.child.terminate();
        let _ = fs::remove_dir_all(&self.socket_dir);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The model loaded in the worker: its directory and its device.
#[derive(Debug, Clone)]
struct LoadedModel {
    model_id: String,
    device: Device,
}

struct Inner {
    state: RuntimeState,
    conn: Option<Connection>,
    model: Option<LoadedModel>,
    last_stats: Option<cfa4_ai_protocol::Stats>,
    last_load_ms: Option<u64>,
}

/// The llama.cpp runtime: one worker process, one loaded model (the worker's `max_jobs` is 1).
pub struct LlamaCppRuntime {
    config: LlamaCppConfig,
    inner: Arc<Mutex<Inner>>,
    /// The CPU and the cards found by the last `enumerate_devices`.
    devices: Mutex<Vec<DeviceDescriptor>>,
    restarts: Arc<AtomicU32>,
    /// Reachable while a run holds `inner`: cancelling and observing must not wait for the run.
    side: Arc<Mutex<Side>>,
}

#[derive(Default)]
struct Side {
    cancel: Option<(Arc<Mutex<BufWriter<UnixStream>>>, Arc<AtomicU64>)>,
    running: Option<LoadedModel>,
}

/// Marks a run as active for its lifetime.
struct Running(Arc<Mutex<Side>>);

impl Running {
    fn new(side: &Arc<Mutex<Side>>, model: &LoadedModel) -> Self {
        side.lock().unwrap_or_else(PoisonError::into_inner).running = Some(model.clone());
        Self(side.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).running = None;
    }
}

fn cpu_descriptor() -> DeviceDescriptor {
    DeviceDescriptor {
        id: "cpu0".into(),
        backend: BackendKind::Cpu,
        name: "system CPU".into(),
        vendor: None,
        total_memory_bytes: None,
        available_memory_bytes: None,
        is_available: true,
        capability_tags: Vec::new(),
    }
}

fn device_id(device: Device) -> String {
    match device {
        Device::Cpu => "cpu0".to_owned(),
        Device::Gpu(i) => format!("gpu{i}"),
    }
}

/// The protocol device for a runtime device id: `cpu`/`cpu0`, or `gpu<N>`.
fn parse_device(id: &str) -> Result<Device, RuntimeError> {
    if id == "cpu" || id == "cpu0" {
        return Ok(Device::Cpu);
    }
    let index = id
        .strip_prefix("gpu")
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|n| *n <= MAX_GPU_INDEX)
        .ok_or_else(|| RuntimeError::DeviceUnavailable(format!("`{id}` is not a llama.cpp device (cpu0 or gpu0..=gpu63)")))?;
    Ok(Device::Gpu(index))
}

fn transition(state: &RuntimeState, next: RuntimeState) -> Result<RuntimeState, RuntimeError> {
    state.transition(next)
}

/// The `messages` prompt the worker expects, from the request input.
fn prompt_json(input: &InferenceInput) -> Result<Vec<u8>, RuntimeError> {
    let messages = match input {
        InferenceInput::Text { prompt } => {
            if prompt.is_empty() {
                return Err(RuntimeError::InvalidRequest("the prompt is empty".into()));
            }
            json!([{ "role": "user", "content": prompt }])
        }
        InferenceInput::Chat { messages } => {
            if messages.is_empty() {
                return Err(RuntimeError::InvalidRequest("the chat has no message".into()));
            }
            let mut out = Vec::with_capacity(messages.len());
            for m in messages {
                if !matches!(m.role.as_str(), "system" | "user" | "assistant") {
                    return Err(RuntimeError::InvalidRequest(format!("chat role `{}` is not supported by the worker", m.role)));
                }
                out.push(json!({ "role": m.role, "content": m.content }));
            }
            Value::Array(out)
        }
        _ => return Err(RuntimeError::InvalidRequest("the llama.cpp worker accepts text or chat input".into())),
    };
    let body = json!({ "messages": messages });
    let bytes = serde_json::to_vec(&body).map_err(|e| RuntimeError::InvalidRequest(e.to_string()))?;
    if bytes.len() > MAX_PROMPT_BYTES {
        return Err(RuntimeError::InvalidRequest("the prompt is larger than the input buffer".into()));
    }
    Ok(bytes)
}

fn json_buffer(shm: String, len: u64) -> Buffer {
    Buffer {
        shm,
        offset: 0,
        len,
        kind: BufferKind::Json,
        width: None,
        height: None,
        stride: None,
        frames: None,
        format: Some(PixelFormat::Utf8Json),
        color: None,
        premultiplied: None,
    }
}

/// The parsed answer of a run: text, finish reason and usage.
struct Answer {
    text: String,
    finish: FinishReason,
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    elapsed_ms: Option<u64>,
}

fn parse_answer(bytes: &[u8]) -> Result<Answer, RuntimeError> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| transport(format!("the answer is not valid JSON: {e}")))?;
    let text = v.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
    let finish = match v.get("finish_reason").and_then(Value::as_str) {
        Some("length") => FinishReason::LengthLimit,
        _ => FinishReason::Completed,
    };
    let usage = v.get("usage");
    let tokens = |k: &str| usage.and_then(|u| u.get(k)).and_then(Value::as_u64);
    Ok(Answer { text, finish, prompt_tokens: tokens("prompt_tokens"), completion_tokens: tokens("completion_tokens"), elapsed_ms: None })
}

impl LlamaCppRuntime {
    /// A stopped runtime over `config`. Call [`InferenceRuntime::start`] to launch the worker.
    #[must_use]
    pub fn new(config: LlamaCppConfig, _runtime: RuntimeConfig) -> Self {
        Self {
            config,
            inner: Arc::new(Mutex::new(Inner { state: RuntimeState::Disabled, conn: None, model: None, last_stats: None, last_load_ms: None })),
            devices: Mutex::new(vec![cpu_descriptor()]),
            restarts: Arc::new(AtomicU32::new(0)),
            side: Arc::default(),
        }
    }

    fn health_of(state: &RuntimeState, model: &Option<LoadedModel>, devices: &[DeviceDescriptor]) -> RuntimeHealth {
        RuntimeHealth {
            state: state.clone(),
            version: adapter_version(),
            active_jobs: 0,
            resident_models: usize::from(model.is_some()),
            available_devices: devices.to_vec(),
            warnings: Vec::new(),
        }
    }

    /// Send one request and wait for its answer with `reply_to == id`; an `error` is mapped.
    fn call(conn: &mut Connection, msg: &Message, reply_to: u64) -> Result<Message, RuntimeError> {
        conn.send(msg)?;
        loop {
            let m = conn.next()?;
            match m {
                Message::Error(e) if e.reply_to == Some(reply_to) => return Err(api_error(e.code, &e.message, e.subcode.as_deref())),
                Message::Stats(s) if s.reply_to == Some(reply_to) => return Ok(Message::Stats(s)),
                Message::Loaded(l) if l.reply_to == reply_to => return Ok(Message::Loaded(l)),
                _ => {}
            }
        }
    }

    fn known_devices(&self) -> Vec<DeviceDescriptor> {
        self.devices.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn side(&self) -> std::sync::MutexGuard<'_, Side> {
        self.side.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lock the runtime state; a poisoned lock is still usable (no panic).
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Run one job on a locked connection; `partial` gets answer pieces as they arrive.
    fn run_job(
        conn: &mut Connection,
        config: &LlamaCppConfig,
        loaded: &LoadedModel,
        request: &InferenceRequest,
        cancel: Option<&CancellationToken>,
        mut partial: Option<&mut dyn FnMut(&str)>,
    ) -> Result<(InferenceResponse, Option<u64>), RuntimeError> {
        if request.task != InferenceTask::TextGeneration && request.task != InferenceTask::ChatCompletion {
            return Err(RuntimeError::InvalidRequest("the llama.cpp worker serves text generation and chat".into()));
        }
        let device = match &request.device_preference {
            DevicePreference::Specific(id) if parse_device(id)? != loaded.device => {
                return Err(RuntimeError::DeviceUnavailable(format!("the model is loaded on {}, not on {id}", device_id(loaded.device))));
            }
            DevicePreference::Backend(BackendKind::Cpu) | DevicePreference::CpuOnly if loaded.device != Device::Cpu => {
                return Err(RuntimeError::DeviceUnavailable("the model is loaded on a GPU, not on the CPU".into()));
            }
            _ => loaded.device,
        };
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            return Err(RuntimeError::Cancelled);
        }
        let prompt = prompt_json(&request.input)?;
        let mut segs = Segments::new(&config.shm_dir);
        let input = segs.create(&prompt, prompt.len())?;
        let output_len = usize::try_from(config.output_bytes).map_err(|_| RuntimeError::InvalidRequest("output buffer too large".into()))?;
        let output = segs.create(&[], output_len)?;
        let mut params = cfa4_ai_protocol::Params::new();
        if let Some(n) = request.options.max_output_tokens {
            params.insert("max_tokens".into(), json!(n));
        }
        if let Some(t) = request.options.temperature {
            params.insert("temperature".into(), json!(t));
        }
        if let Some(ms) = request.deadline_ms {
            let secs = (ms / 1000).clamp(1, 86_400);
            params.insert("timeout_s".into(), json!(secs));
        }
        let run_id = conn.next_id();
        let job = request.job_id.clone();
        let inputs = BTreeMap::from([("prompt".to_owned(), json_buffer(input, prompt.len() as u64))]);
        let outputs = BTreeMap::from([("text".to_owned(), json_buffer(output, config.output_bytes))]);
        let msg = Message::Run(Run {
            id: run_id,
            job: job.clone(),
            implementation: IMPL_ID.to_owned(),
            device,
            inputs,
            outputs,
            params,
            tier: Tier::Standard,
            seed: request.options.seed,
            range: None,
            chunk: None,
            sequence: None,
        });
        conn.send(&msg)?;
        let started = Instant::now();
        let deadline = started + request.deadline_ms.map_or(DEFAULT_DEADLINE, Duration::from_millis);

        // A watcher sends `cancel` while this thread waits for the answer.
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watcher = cancel.map(|token| {
            let writer = conn.writer.clone();
            let ids = conn.ids.clone();
            let job2 = job.clone();
            let stop2 = stop.clone();
            let token = token.clone();
            thread::spawn(move || {
                while !stop2.load(Ordering::SeqCst) {
                    if token.is_cancelled() {
                        Connection::cancel_from_thread(&writer, &ids, &job2);
                        return;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
            })
        });

        let outcome = loop {
            if Instant::now() > deadline {
                break Err(RuntimeError::Timeout);
            }
            match conn.next() {
                Ok(Message::Partial(p)) if p.reply_to == run_id => {
                    let answer = p.channel.is_none() || p.channel == Some(PartialChannel::Answer);
                    if answer && let Some(cb) = partial.as_deref_mut() {
                        cb(&p.text);
                    }
                }
                Ok(Message::Progress(_)) => {}
                Ok(Message::Result(r)) if r.reply_to == run_id => {
                    let Some(out) = r.outputs.get("text") else {
                        break Err(transport("the worker returned no text output"));
                    };
                    if out.len > config.output_bytes {
                        break Err(transport("the answer is larger than the output buffer"));
                    }
                    let len = usize::try_from(out.len).map_err(transport)?;
                    match segs.read(&out.shm, len).and_then(|bytes| parse_answer(&bytes)) {
                        Ok(mut a) => {
                            a.elapsed_ms = r.metrics.as_ref().and_then(|m| m.elapsed_ms);
                            break Ok(a);
                        }
                        Err(e) => break Err(e),
                    }
                }
                Ok(Message::Error(e)) if e.reply_to == Some(run_id) => break Err(api_error(e.code, &e.message, e.subcode.as_deref())),
                Ok(other) => break Err(transport(format!("unexpected `{}` during a run", other.kind()))),
                Err(e) => break Err(e),
            }
        };
        stop.store(true, Ordering::SeqCst);
        if let Some(w) = watcher {
            let _ = w.join();
        }
        let answer = outcome?;
        let response = InferenceResponse {
            job_id: job,
            output: InferenceOutput::Text { content: answer.text },
            finish_reason: answer.finish,
            usage: Some(InferenceUsage {
                input_tokens: answer.prompt_tokens,
                output_tokens: answer.completion_tokens,
                elapsed_ms: answer.elapsed_ms.unwrap_or_else(|| u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)),
                peak_ram_bytes: None,
                peak_vram_bytes: None,
            }),
            device_used: Some(device_id(device)),
            device_requested: Some(request.device_preference.clone()),
            warnings: Vec::new(),
        };
        Ok((response, answer.elapsed_ms))
    }
}

#[async_trait]
impl cfa4_ai_runtime_api::InferenceRuntime for LlamaCppRuntime {
    async fn start(&self, config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
        config.validate()?;
        if !config.enabled {
            return Err(RuntimeError::RuntimeUnavailable);
        }
        let mut inner = self.lock();
        if matches!(inner.state, RuntimeState::Ready) && inner.conn.is_some() {
            return Ok(Self::health_of(&inner.state, &inner.model, &self.known_devices()));
        }
        let starting = transition(&inner.state, RuntimeState::Starting)?;
        inner.state = starting;
        if inner.conn.is_some() {
            self.restarts.fetch_add(1, Ordering::Relaxed);
        }
        match Connection::start(&self.config) {
            Ok(conn) => {
                self.side().cancel = Some((conn.writer.clone(), conn.ids.clone()));
                inner.conn = Some(conn);
                inner.state = transition(&inner.state, RuntimeState::Ready)?;
                Ok(Self::health_of(&inner.state, &inner.model, &self.known_devices()))
            }
            Err(e) => {
                inner.state = RuntimeState::Failed { code: "startup_failed".into(), message: e.to_string() };
                Err(e)
            }
        }
    }

    async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
        if let Some(model) = self.side().running.clone() {
            return Ok(Self::health_of(&RuntimeState::Ready, &Some(model), &self.known_devices()));
        }
        let inner = self.lock();
        Ok(Self::health_of(&inner.state, &inner.model, &self.known_devices()))
    }

    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
        let mut devices = vec![cpu_descriptor()];
        if let Some(engine) = self.config.gpu_engine.clone() {
            let gpus = tokio::task::spawn_blocking(move || crate::devices::list_gpus(&engine))
                .await
                .map_err(|e| RuntimeError::Internal(format!("listing the GPUs failed: {e}")))?;
            devices.extend(gpus);
        }
        self.devices.lock().unwrap_or_else(PoisonError::into_inner).clone_from(&devices);
        Ok(devices)
    }

    async fn load_model(&self, model_id: &ModelId, device: Option<DeviceId>, cancel: CancellationToken) -> Result<ModelStatus, RuntimeError> {
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let dir = Path::new(model_id);
        if !dir.is_absolute() || !dir.is_dir() {
            return Err(RuntimeError::ModelIntegrity(format!("the model folder `{model_id}` is not an absolute directory")));
        }
        let device = match device.as_deref() {
            Some(id) => parse_device(id)?,
            None => Device::Cpu,
        };
        let mut inner = self.lock();
        let Some(conn) = inner.conn.as_mut() else {
            return Err(RuntimeError::RuntimeUnavailable);
        };
        let started = Instant::now();
        let id = conn.next_id();
        let weights_dir = dir.to_string_lossy().into_owned();
        let msg = Message::Load(Load { id, implementation: IMPL_ID.to_owned(), device, precision: None, weights_dir: Some(weights_dir) });
        match Self::call(conn, &msg, id)? {
            Message::Loaded(l) => {
                inner.last_load_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
                inner.model = Some(LoadedModel { model_id: model_id.clone(), device });
                let device_id = device_id(device);
                if l.vram_mb > 0 {
                    inner.last_stats = Some(cfa4_ai_protocol::Stats {
                        id: 0,
                        reply_to: None,
                        loaded: vec![cfa4_ai_protocol::Residency { implementation: IMPL_ID.to_owned(), device, vram_mb: l.vram_mb }],
                        rss_mb: None,
                    });
                }
                Ok(ModelStatus {
                    manifest: ModelManifest {
                        id: model_id.clone(),
                        display_name: model_id.clone(),
                        local_path: dir.to_path_buf(),
                        format: "gguf".to_owned(),
                        file_size_bytes: 0,
                        sha256: None,
                        source_uri: None,
                        model_license: None,
                        accepted_license: true,
                        user_installed: true,
                        runtime_compatibility: vec![IMPL_ID.to_owned()],
                        task_capabilities: vec!["text_generation".to_owned(), "chat_completion".to_owned()],
                    },
                    state: ModelState::Resident,
                    estimate: None,
                    resident_devices: vec![device_id],
                    last_error: None,
                })
            }
            other => Err(transport(format!("unexpected `{}` after load", other.kind()))),
        }
    }

    async fn unload_model(&self, model_id: &ModelId) -> Result<(), RuntimeError> {
        let mut inner = self.lock();
        if inner.model.as_ref().is_some_and(|m| m.model_id != *model_id) {
            return Err(RuntimeError::InvalidRequest("another model is loaded".into()));
        }
        let answer = {
            let Some(conn) = inner.conn.as_mut() else {
                return Err(RuntimeError::RuntimeUnavailable);
            };
            let id = conn.next_id();
            let msg = Message::Unload(Unload { id, implementation: IMPL_ID.to_owned(), device: None });
            Self::call(conn, &msg, id)
        };
        if let Ok(Message::Stats(s)) = answer {
            inner.last_stats = Some(s);
        }
        inner.model = None;
        Ok(())
    }

    async fn submit(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        let mut inner = self.lock();
        let Some(loaded) = inner.model.clone() else {
            return Err(RuntimeError::ModelIntegrity("no model is loaded".into()));
        };
        let Some(conn) = inner.conn.as_mut() else {
            return Err(RuntimeError::RuntimeUnavailable);
        };
        let _running = Running::new(&self.side, &loaded);
        let (response, _) = Self::run_job(conn, &self.config, &loaded, &request, Some(&cancel), None)?;
        Ok(response)
    }

    async fn submit_stream(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        {
            let inner = self.lock();
            if inner.conn.is_none() {
                return Err(RuntimeError::RuntimeUnavailable);
            }
            if inner.model.is_none() {
                return Err(RuntimeError::ModelIntegrity("no model is loaded".into()));
            }
        }
        let (tx, rx) = tokio::sync::mpsc::channel(32);
        let config = self.config.clone();
        let request2 = request.clone();
        // The run thread owns a handle of the shared state: no borrowed reference, no `unsafe`.
        let inner = self.inner.clone();
        let side = self.side.clone();
        thread::spawn(move || {
            let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(mut conn) = guard.conn.take() else {
                let _ = tx.blocking_send(Err(RuntimeError::RuntimeUnavailable));
                return;
            };
            let Some(loaded) = guard.model.clone() else {
                guard.conn = Some(conn);
                let _ = tx.blocking_send(Err(RuntimeError::ModelIntegrity("no model is loaded".into())));
                return;
            };
            let running = Running::new(&side, &loaded);
            let mut send_failed = false;
            let result = {
                let tx2 = tx.clone();
                let mut on_partial = |piece: &str| {
                    if !send_failed && tx2.blocking_send(Ok(InferenceChunk::Text { delta: piece.to_owned() })).is_err() {
                        send_failed = true;
                    }
                };
                Self::run_job(&mut conn, &config, &loaded, &request2, Some(&cancel), Some(&mut on_partial))
            };
            guard.conn = Some(conn);
            drop(running);
            drop(guard);
            match result {
                Ok((response, _)) => {
                    let _ = tx.blocking_send(Ok(InferenceChunk::Final {
                        finish_reason: response.finish_reason,
                        usage: response.usage,
                        device_used: response.device_used,
                        warnings: response.warnings,
                    }));
                }
                Err(e) => {
                    let _ = tx.blocking_send(Err(e));
                }
            }
        });
        Ok(rx)
    }

    async fn cancel_job(&self, job_id: &cfa4_ai_runtime_api::JobId) -> Result<(), RuntimeError> {
        let Some((writer, ids)) = self.side().cancel.clone() else {
            return Err(RuntimeError::RuntimeUnavailable);
        };
        Connection::cancel_from_thread(&writer, &ids, job_id);
        Ok(())
    }

    async fn shutdown(&self) -> Result<(), RuntimeError> {
        let mut inner = self.lock();
        self.side().cancel = None;
        if let Some(mut conn) = inner.conn.take() {
            conn.shutdown();
        }
        inner.model = None;
        if matches!(inner.state, RuntimeState::Ready | RuntimeState::Degraded { .. }) {
            let stopping = transition(&inner.state, RuntimeState::Stopping)?;
            inner.state = transition(&stopping, RuntimeState::Stopped)?;
        }
        Ok(())
    }

    async fn metrics(&self) -> Result<RuntimeMetrics, RuntimeError> {
        if self.side().running.is_some() {
            let restarts = self.restarts.load(Ordering::Relaxed);
            return Ok(RuntimeMetrics { restarts, ..Default::default() });
        }
        let inner = self.lock();
        let vram_mb = inner.last_stats.as_ref().map(|s| s.loaded.iter().map(|r| r.vram_mb).sum::<u64>()).unwrap_or(0);
        let ram_mb = inner.last_stats.as_ref().and_then(|s| s.rss_mb).unwrap_or(0);
        Ok(RuntimeMetrics {
            model_load_ms: inner.last_load_ms,
            vram_bytes: (vram_mb > 0).then(|| vram_mb.saturating_mul(1 << 20)),
            ram_bytes: (ram_mb > 0).then(|| ram_mb.saturating_mul(1 << 20)),
            restarts: self.restarts.load(Ordering::Relaxed),
            ..RuntimeMetrics::default()
        })
    }
}

/// The llama.cpp provider factory: `llm-llamacpp`, text generation and chat over the existing worker.
#[derive(Debug, Clone)]
pub struct LlamaCppFactory {
    config: LlamaCppConfig,
}

impl LlamaCppFactory {
    #[must_use]
    pub fn new(config: LlamaCppConfig) -> Self {
        Self { config }
    }
}

#[async_trait]
impl RuntimeProviderFactory for LlamaCppFactory {
    fn provider_id(&self) -> &'static str {
        IMPL_ID
    }

    fn supported_tasks(&self) -> Vec<InferenceTask> {
        vec![InferenceTask::TextGeneration, InferenceTask::ChatCompletion]
    }

    async fn probe(&self) -> Result<ProviderProbe, RuntimeError> {
        let incompatibilities: Vec<String> = self.config.validate().err().into_iter().collect();
        Ok(ProviderProbe {
            available: incompatibilities.is_empty(),
            version: Some(adapter_version()),
            backends: vec![BackendKind::Cpu, BackendKind::Cuda],
            devices: vec![cpu_descriptor()],
            incompatibilities,
        })
    }

    async fn create(&self, config: RuntimeConfig) -> Result<Box<dyn cfa4_ai_runtime_api::InferenceRuntime>, RuntimeError> {
        config.validate()?;
        self.config.validate().map_err(RuntimeError::StartupFailed)?;
        Ok(Box::new(LlamaCppRuntime::new(self.config.clone(), config)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_ids_round_trip_and_unknown_ids_are_refused() {
        assert_eq!(parse_device("cpu").expect("cpu"), Device::Cpu);
        assert_eq!(parse_device("cpu0").expect("cpu0"), Device::Cpu);
        assert_eq!(parse_device("gpu0").expect("gpu0"), Device::Gpu(0));
        assert_eq!(parse_device("gpu63").expect("gpu63"), Device::Gpu(63));
        assert_eq!(device_id(Device::Gpu(1)), "gpu1");
        assert!(parse_device("gpu64").is_err());
        assert!(parse_device("cuda:0").is_err());
        assert!(parse_device("metal").is_err());
    }

    #[test]
    fn prompts_become_the_workers_message_list() {
        let bytes = prompt_json(&InferenceInput::Text { prompt: "hello".into() }).expect("text");
        let v: Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(v, json!({"messages": [{"role": "user", "content": "hello"}]}));
        assert!(prompt_json(&InferenceInput::Text { prompt: String::new() }).is_err());
        let chat = InferenceInput::Chat { messages: vec![cfa4_ai_runtime_api::ChatMessage { role: "user".into(), content: "x".into() }] };
        assert!(prompt_json(&chat).is_ok());
        let bad = InferenceInput::Chat { messages: vec![cfa4_ai_runtime_api::ChatMessage { role: "tool".into(), content: "x".into() }] };
        assert!(prompt_json(&bad).is_err());
        assert!(prompt_json(&InferenceInput::Structured { payload: json!({}) }).is_err());
    }

    #[test]
    fn the_answer_json_is_read_with_unknown_usage_left_unknown() {
        let a = parse_answer(br#"{"text":"hi","finish_reason":"stop","usage":{"prompt_tokens":3,"completion_tokens":4}}"#).expect("answer");
        assert_eq!((a.text.as_str(), a.finish), ("hi", FinishReason::Completed));
        assert_eq!((a.prompt_tokens, a.completion_tokens), (Some(3), Some(4)));
        let b = parse_answer(br#"{"text":"x","finish_reason":"length"}"#).expect("answer");
        assert_eq!(b.finish, FinishReason::LengthLimit);
        assert!(b.prompt_tokens.is_none());
        assert!(parse_answer(b"not json").is_err());
    }

    #[test]
    fn a_bad_configuration_is_a_reason_not_a_panic() {
        let cfg = LlamaCppConfig::new("/nonexistent/worker", "/nonexistent/llama-server", "/nonexistent/runtime");
        assert!(cfg.validate().is_err());
        let mut cfg = LlamaCppConfig::new(std::env::current_exe().unwrap_or_default(), std::env::current_exe().unwrap_or_default(), "/tmp");
        cfg.threads = 0;
        assert!(cfg.validate().is_err());
        cfg.threads = 4;
        cfg.output_bytes = MAX_OUTPUT_BYTES + 1;
        assert!(cfg.validate().is_err());
    }
}
