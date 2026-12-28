//! vLLM and SGLang runtime providers (CFA4-MODEL-RUNTIME-MANAGER-001 MR-07, AC-07): two separate
//! engines, each in its own child process, each a separate provider behind
//! [`RuntimeProviderFactory`] and [`InferenceRuntime`].
//!
//! Both engines serve the OpenAI-compatible HTTP API (`/health`, `/v1/chat/completions` with
//! server-sent-event streaming). The provider starts the user's own program with a minimal
//! environment through [`ManagedChild`] (own process group, bounded stop), waits for `/health`,
//! and then drives chat requests over the connection:
//! - vLLM runs on a private Unix domain socket (`--uds`), inside the run's private 0700 directory,
//! - SGLang runs on a loopback TCP port (`--host 127.0.0.1 --port <free port>`).
//!
//! A random API key is passed to the engine (`--api-key`) and sent as the `Bearer` token; the key
//! goes on the command line of the engine process like the engine's other arguments.
//! Nothing is downloaded and nothing is searched on `PATH`: the program is the user's absolute
//! path (vLLM: the `vllm` executable; SGLang: the Python interpreter of the environment, started
//! as `-m sglang.launch_server`).
//!
//! Job control uses the existing trait (AC-07). There is no cancel endpoint in the OpenAI API: a
//! cancel closes the provider's connection, and the engine stops the generation when its client
//! goes away. The provider stops its side within [`CANCEL_STOP_TIMEOUT`] (one short read tick),
//! and an orderly stop of the process waits at most `shutdown_timeout`. `submit` ran as one
//! request (`stream: false`); `submit_stream` uses `stream: true` and sends answer pieces as they
//! arrive; both end with the complete answer, the finish reason and the usage.
//!
//! One job at a time per provider (the loaded model is one engine process). The model is an
//! absolute directory (the Hugging Face model folder the user already has); it is named
//! `--served-model-name cfa4` on the engine and `cfa4` in every request.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use cfa4_ai_runtime_api::{
    BackendKind, DeviceDescriptor, DeviceId, DevicePreference, FinishReason, InferenceChunk, InferenceInput, InferenceOutput, InferenceRequest,
    InferenceResponse, InferenceStream, InferenceTask, InferenceUsage, JobId, ModelId, ModelManifest, ModelState, ModelStatus, ProviderProbe, RuntimeConfig,
    RuntimeError, RuntimeHealth, RuntimeMetrics, RuntimeProviderFactory, RuntimeState, RuntimeVersion,
};
use cfa4_runtime_supervisor::{ChildSpec, ManagedChild};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::http::{self, HttpError, MAX_ERROR_BODY, Next};

/// The provider id of the vLLM engine.
pub const VLLM_PROVIDER_ID: &str = "llm-vllm";
/// The provider id of the SGLang engine.
pub const SGLANG_PROVIDER_ID: &str = "llm-sglang";
/// How long the provider's own side may take to stop a cancelled job (AC-07): it checks the
/// cancel flag on every read tick of this length and then closes the connection.
pub const CANCEL_STOP_TIMEOUT: Duration = Duration::from_millis(500);
/// The model name every request uses (the engine is started with `--served-model-name`).
const SERVED_MODEL_NAME: &str = "cfa4";
/// Longest prompt accepted (bytes).
pub const MAX_PROMPT_BYTES: usize = 8 << 20;
/// Largest generated answer kept (bytes).
pub const MAX_TEXT_BYTES: usize = 32 << 20;
/// Largest response body kept for a non-streamed answer or an error status.
const MAX_BODY_BYTES: usize = 64 << 20;
/// Read timeout of the connection: the tick at which a cancel or a deadline is looked at.
const READ_TICK: Duration = Duration::from_millis(100);
/// Write timeout of a request.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long connecting to the engine may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// Default time the engine may take to become ready after it was started.
const DEFAULT_LOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// Default bounded stop of the engine process.
const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

/// The two engines this module serves: both speak the OpenAI-compatible HTTP API in their own
/// child process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAiEngine {
    Vllm,
    Sglang,
}

impl OpenAiEngine {
    /// Stable engine id and provider id (`llm-vllm`, `llm-sglang`).
    #[must_use]
    pub fn provider_id(self) -> &'static str {
        match self {
            Self::Vllm => VLLM_PROVIDER_ID,
            Self::Sglang => SGLANG_PROVIDER_ID,
        }
    }

    /// The engine name in messages and metrics.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Vllm => "vLLM",
            Self::Sglang => "SGLang",
        }
    }
}

fn adapter_version(engine: OpenAiEngine) -> RuntimeVersion {
    RuntimeVersion {
        cfa4_adapter_version: env!("CARGO_PKG_VERSION").to_owned(),
        upstream_magnitude_revision: format!("{} (user-installed, OpenAI-compatible HTTP API)", engine.name()),
        engine_abi: None,
        build_profile: "cfa4-llm-worker openai provider".to_owned(),
    }
}

/// How to start one engine provider. Every path is absolute; nothing is searched on `PATH`.
#[derive(Debug, Clone)]
pub struct OpenAiConfig {
    /// Which engine this provider runs.
    pub engine: OpenAiEngine,
    /// The user-installed program: vLLM: the `vllm` executable (`serve <model> ...`);
    /// SGLang: the Python interpreter of the environment (`-m sglang.launch_server ...`).
    pub program: PathBuf,
    /// Absolute directory for the private runtime directory of each run.
    pub runtime_dir: PathBuf,
    /// Context size in tokens passed to the engine.
    pub context: u32,
    /// How long the engine may take to load the model and answer `/health`.
    pub load_timeout: Duration,
    /// Bounded stop of the engine process (wait, then kill).
    pub shutdown_timeout: Duration,
}

impl OpenAiConfig {
    /// A configuration with the standard values; [`validate`](Self::validate) checks the rest.
    #[must_use]
    pub fn new(engine: OpenAiEngine, program: impl Into<PathBuf>, runtime_dir: impl Into<PathBuf>) -> Self {
        Self {
            engine,
            program: program.into(),
            runtime_dir: runtime_dir.into(),
            context: 8192,
            load_timeout: DEFAULT_LOAD_TIMEOUT,
            shutdown_timeout: DEFAULT_SHUTDOWN_TIMEOUT,
        }
    }

    /// Checks every setting. The error is a plain reason, never a panic.
    pub fn validate(&self) -> Result<(), String> {
        if !self.program.is_absolute() {
            return Err(format!("the {} program path must be absolute", self.engine.name()));
        }
        if !self.program.is_file() {
            return Err(format!("the {} program {} is not a file", self.engine.name(), self.program.display()));
        }
        if !self.runtime_dir.is_absolute() {
            return Err("the runtime directory must be absolute".to_owned());
        }
        if !(256..=1 << 20).contains(&self.context) {
            return Err("context must be 256..=1048576".to_owned());
        }
        if self.load_timeout.is_zero() {
            return Err("the load timeout must be non-zero".to_owned());
        }
        if self.shutdown_timeout.is_zero() {
            return Err("the shutdown timeout must be non-zero".to_owned());
        }
        Ok(())
    }
}

fn transport(engine: OpenAiEngine, e: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::EngineCrashed(format!("{} transport: {e}", engine.name()))
}

fn looks_like_oom(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    ["out of memory", "outofmemoryerror", "cuda oom", "cuda error: out of memory", "cannot allocate memory"].iter().any(|k| t.contains(k))
}

fn engine_message(engine: OpenAiEngine, message: &str) -> RuntimeError {
    let text = format!("the {} engine failed the request: {message}", engine.name());
    if looks_like_oom(&text) { RuntimeError::ResourceRejected(text) } else { RuntimeError::EngineCrashed(text) }
}

fn status_error(engine: OpenAiEngine, status: u16, body: &str) -> RuntimeError {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.pointer("/error/message").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| body.trim().to_owned());
    let text = format!("the {} engine answered {status}: {message}", engine.name());
    if looks_like_oom(&text) {
        RuntimeError::ResourceRejected(text)
    } else if matches!(status, 400 | 404 | 422) {
        RuntimeError::InvalidRequest(text)
    } else {
        RuntimeError::EngineCrashed(text)
    }
}

fn random_hex() -> Result<String, std::io::Error> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

static RUN_COUNTER: AtomicU64 = AtomicU64::new(0);

fn private_dir(base: &Path, engine: OpenAiEngine) -> Result<PathBuf, RuntimeError> {
    fs::create_dir_all(base).map_err(|e| transport(engine, format!("cannot create {}: {e}", base.display())))?;
    let dir = base.join(format!(
        "cfa4-{}-{}-{:x}-{:x}",
        engine.provider_id().replace("llm-", ""),
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0),
        RUN_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|e| transport(engine, format!("cannot create {}: {e}", dir.display())))?;
    Ok(dir)
}

/// Where the provider reaches the engine.
#[derive(Debug, Clone)]
enum Endpoint {
    Unix(PathBuf),
    Tcp(SocketAddr),
}

/// A connected stream to the engine: a Unix socket or a loopback TCP socket.
trait Io: Read + Write {}
impl<T: Read + Write> Io for T {}

impl Endpoint {
    fn connect(&self) -> Result<Box<dyn Io>, std::io::Error> {
        match self {
            Self::Unix(path) => {
                let s = UnixStream::connect(path)?;
                s.set_read_timeout(Some(READ_TICK))?;
                s.set_write_timeout(Some(WRITE_TIMEOUT))?;
                Ok(Box::new(s))
            }
            Self::Tcp(addr) => {
                let s = TcpStream::connect_timeout(addr, CONNECT_TIMEOUT)?;
                s.set_read_timeout(Some(READ_TICK))?;
                s.set_write_timeout(Some(WRITE_TIMEOUT))?;
                Ok(Box::new(s))
            }
        }
    }
}

/// A free loopback port for the engine (SGLang only knows a host and a port).
fn free_loopback_port(engine: OpenAiEngine) -> Result<u16, RuntimeError> {
    let listener = TcpListener::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).map_err(|e| transport(engine, format!("no free loopback port: {e}")))?;
    let port = listener.local_addr().map_err(|e| transport(engine, e))?.port();
    drop(listener);
    Ok(port)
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

/// The device for a runtime device id: `cpu`/`cpu0`, or `gpu<N>` (0..=63).
fn parse_device(id: &str) -> Result<Device, RuntimeError> {
    if id == "cpu" || id == "cpu0" {
        return Ok(Device::Cpu);
    }
    let index = id
        .strip_prefix("gpu")
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|n| *n <= 63)
        .ok_or_else(|| RuntimeError::DeviceUnavailable(format!("`{id}` is not an engine device (cpu0 or gpu0..=gpu63)")))?;
    Ok(Device::Gpu(index))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Device {
    Cpu,
    Gpu(u8),
}

fn device_id(device: Device) -> String {
    match device {
        Device::Cpu => "cpu0".to_owned(),
        Device::Gpu(i) => format!("gpu{i}"),
    }
}

/// One running engine process of this provider.
struct RunningEngine {
    child: ManagedChild,
    endpoint: Endpoint,
    key: String,
    dir: PathBuf,
}

impl RunningEngine {
    fn stop(&mut self) {
        let _ = self.child.terminate();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Drop for RunningEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug, Clone)]
struct LoadedModel {
    model_id: String,
    device: Device,
}

struct Inner {
    state: RuntimeState,
    engine: Option<RunningEngine>,
    model: Option<LoadedModel>,
    last_load_ms: Option<u64>,
}

/// The active job: its id and the stop flag `cancel_job` sets.
type ActiveJob = Arc<Mutex<Option<(String, Arc<AtomicBool>)>>>;

/// The shared OpenAI-compatible runtime: one engine process, one loaded model, one job at a time.
pub struct OpenAiRuntime {
    config: OpenAiConfig,
    inner: Arc<Mutex<Inner>>,
    active: ActiveJob,
    restarts: Arc<AtomicU32>,
}

/// The parsed answer of one run: text, finish reason and usage.
struct Answer {
    text: String,
    finish: FinishReason,
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
}

impl Answer {
    fn new() -> Self {
        Self { text: String::new(), finish: FinishReason::Completed, prompt_tokens: None, completion_tokens: None }
    }

    fn finish_reason(&mut self, reason: &str) {
        self.finish = if reason == "length" { FinishReason::LengthLimit } else { FinishReason::Completed };
    }

    fn usage(&mut self, usage: &Value) {
        self.prompt_tokens = usage.get("prompt_tokens").and_then(Value::as_u64).or(self.prompt_tokens);
        self.completion_tokens = usage.get("completion_tokens").and_then(Value::as_u64).or(self.completion_tokens);
    }
}

fn check_stop(deadline: Instant, cancel: &CancellationToken, stop: &AtomicBool) -> Result<(), RuntimeError> {
    if stop.load(Ordering::SeqCst) || cancel.is_cancelled() {
        return Err(RuntimeError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(RuntimeError::Timeout);
    }
    Ok(())
}

/// The OpenAI chat request body of one InferenceRequest.
fn chat_body(request: &InferenceRequest, stream: bool) -> Result<Vec<u8>, RuntimeError> {
    if request.task != InferenceTask::TextGeneration && request.task != InferenceTask::ChatCompletion {
        return Err(RuntimeError::InvalidRequest("the OpenAI-compatible engines serve text generation and chat".into()));
    }
    if request.options.structured_output_schema.is_some() {
        return Err(RuntimeError::InvalidRequest("structured output schema is not passed to the OpenAI-compatible engines".into()));
    }
    let messages: Vec<Value> = match &request.input {
        InferenceInput::Text { prompt } => {
            if prompt.is_empty() {
                return Err(RuntimeError::InvalidRequest("the prompt is empty".into()));
            }
            vec![json!({ "role": "user", "content": prompt })]
        }
        InferenceInput::Chat { messages } => {
            if messages.is_empty() {
                return Err(RuntimeError::InvalidRequest("the chat has no message".into()));
            }
            let mut out = Vec::with_capacity(messages.len());
            for m in messages {
                if !matches!(m.role.as_str(), "system" | "user" | "assistant") {
                    return Err(RuntimeError::InvalidRequest(format!("chat role `{}` is not supported by the engines", m.role)));
                }
                out.push(json!({ "role": m.role, "content": m.content }));
            }
            out
        }
        _ => return Err(RuntimeError::InvalidRequest("the OpenAI-compatible engines accept text or chat input".into())),
    };
    let mut body = json!({
        "model": SERVED_MODEL_NAME,
        "messages": messages,
        "stream": stream,
    });
    if stream {
        body["stream_options"] = json!({ "include_usage": true });
    }
    if let Some(n) = request.options.max_output_tokens {
        body["max_tokens"] = json!(n);
    }
    if let Some(t) = request.options.temperature {
        body["temperature"] = json!(t);
    }
    if let Some(p) = request.options.top_p {
        body["top_p"] = json!(p);
    }
    if let Some(seed) = request.options.seed {
        body["seed"] = json!(seed);
    }
    if !request.options.stop_sequences.is_empty() {
        body["stop"] = json!(request.options.stop_sequences);
    }
    let bytes = serde_json::to_vec(&body).map_err(|e| RuntimeError::InvalidRequest(e.to_string()))?;
    if bytes.len() > MAX_PROMPT_BYTES + 64 * 1024 {
        return Err(RuntimeError::InvalidRequest("the prompt is larger than the input bound".into()));
    }
    Ok(bytes)
}

/// The device check: a specific device must be the loaded one; `CpuOnly` must not be a GPU.
fn check_device(loaded: Device, preference: &DevicePreference) -> Result<(), RuntimeError> {
    match preference {
        DevicePreference::Specific(id) if parse_device(id)? != loaded => {
            Err(RuntimeError::DeviceUnavailable(format!("the model is loaded on {}, not on {id}", device_id(loaded))))
        }
        DevicePreference::Backend(BackendKind::Cpu) | DevicePreference::CpuOnly if loaded != Device::Cpu => {
            Err(RuntimeError::DeviceUnavailable("the model is loaded on a GPU, not on the CPU".into()))
        }
        _ => Ok(()),
    }
}

impl OpenAiRuntime {
    /// A stopped runtime over `config`. Call [`InferenceRuntime::start`] to enable it.
    #[must_use]
    pub fn new(config: OpenAiConfig, _runtime: RuntimeConfig) -> Self {
        Self {
            config,
            inner: Arc::new(Mutex::new(Inner { state: RuntimeState::Disabled, engine: None, model: None, last_load_ms: None })),
            active: Arc::new(Mutex::new(None)),
            restarts: Arc::new(AtomicU32::new(0)),
        }
    }

    fn engine(&self) -> OpenAiEngine {
        self.config.engine
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn health_of(engine: OpenAiEngine, state: &RuntimeState, model: &Option<LoadedModel>) -> RuntimeHealth {
        RuntimeHealth {
            state: state.clone(),
            version: adapter_version(engine),
            active_jobs: 0,
            resident_models: usize::from(model.is_some()),
            available_devices: vec![cpu_descriptor()],
            warnings: Vec::new(),
        }
    }

    fn transition(state: &RuntimeState, next: RuntimeState) -> Result<RuntimeState, RuntimeError> {
        state.transition(next)
    }

    /// Starts the engine process for `model_dir` on `device` and waits until `/health` answers 200.
    fn spawn_engine(&self, model_dir: &Path, device: Device, abort: &dyn Fn() -> bool) -> Result<RunningEngine, RuntimeError> {
        let engine = self.engine();
        let dir = private_dir(&self.config.runtime_dir, engine)?;
        let key = match random_hex() {
            Ok(k) => k,
            Err(e) => {
                let _ = fs::remove_dir_all(&dir);
                return Err(transport(engine, format!("no random numbers: {e}")));
            }
        };
        let model = model_dir.to_string_lossy().into_owned();
        let context = self.config.context.to_string();
        let (endpoint, args): (Endpoint, Vec<OsString>) = match engine {
            OpenAiEngine::Vllm => {
                let socket = dir.join("engine.sock");
                let args = vec![
                    "serve".into(),
                    model.into(),
                    "--uds".into(),
                    socket.clone().into_os_string(),
                    "--served-model-name".into(),
                    SERVED_MODEL_NAME.into(),
                    "--max-model-len".into(),
                    context.into(),
                    "--api-key".into(),
                    key.clone().into(),
                ];
                (Endpoint::Unix(socket), args)
            }
            OpenAiEngine::Sglang => {
                let port = match free_loopback_port(engine) {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = fs::remove_dir_all(&dir);
                        return Err(e);
                    }
                };
                let args = vec![
                    "-m".into(),
                    "sglang.launch_server".into(),
                    "--model-path".into(),
                    model.into(),
                    "--host".into(),
                    IpAddr::V4(Ipv4Addr::LOCALHOST).to_string().into(),
                    "--port".into(),
                    port.to_string().into(),
                    "--served-model-name".into(),
                    SERVED_MODEL_NAME.into(),
                    "--context-length".into(),
                    context.into(),
                    "--api-key".into(),
                    key.clone().into(),
                ];
                (Endpoint::Tcp(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)), args)
            }
        };
        // Minimal environment: the engine's device, and the host's HOME, PATH and library path when
        // they exist (a Python engine needs its usual user paths; nothing else is inherited).
        let mut env: Vec<(OsString, OsString)> = Vec::new();
        match device {
            Device::Cpu => {}
            Device::Gpu(i) => env.push(("CUDA_VISIBLE_DEVICES".into(), i.to_string().into())),
        }
        for name in ["HOME", "PATH", "LD_LIBRARY_PATH"] {
            if let Some(value) = std::env::var_os(name) {
                env.push((name.into(), value));
            }
        }
        let spec = ChildSpec { binary: self.config.program.clone(), args, env, shutdown_timeout: self.config.shutdown_timeout };
        let mut child = match ManagedChild::spawn(&spec) {
            Ok(c) => c,
            Err(e) => {
                let _ = fs::remove_dir_all(&dir);
                return Err(RuntimeError::StartupFailed(format!("cannot start the {} engine {}: {e}", engine.name(), self.config.program.display())));
            }
        };
        let started = Instant::now();
        loop {
            if abort() {
                child.kill_and_reap();
                let _ = fs::remove_dir_all(&dir);
                return Err(RuntimeError::Cancelled);
            }
            if let Ok(Some(status)) = child.exit_status() {
                let _ = fs::remove_dir_all(&dir);
                return Err(RuntimeError::StartupFailed(format!("the {} engine exited at start ({status})", engine.name())));
            }
            if started.elapsed() >= self.config.load_timeout {
                child.kill_and_reap();
                let _ = fs::remove_dir_all(&dir);
                return Err(RuntimeError::StartupFailed(format!("the {} engine was not ready within {} s", engine.name(), self.config.load_timeout.as_secs())));
            }
            if health_ok(&endpoint, &key) {
                return Ok(RunningEngine { child, endpoint, key, dir });
            }
            thread::sleep(Duration::from_millis(200));
        }
    }

    /// One chat request over the engine's endpoint; `partial` gets the answer pieces of a stream.
    fn run_chat(
        engine: OpenAiEngine,
        endpoint: &Endpoint,
        key: &str,
        body: &[u8],
        stream: bool,
        deadline: Instant,
        cancel: &CancellationToken,
        stop: &AtomicBool,
        mut partial: Option<&mut dyn FnMut(&str)>,
    ) -> Result<Answer, RuntimeError> {
        let mut conn = endpoint.connect().map_err(|e| transport(engine, format!("cannot reach the engine: {e}")))?;
        http::send_request(&mut conn, "POST", "/v1/chat/completions", key, Some(body)).map_err(|e| transport(engine, e))?;
        let mut why: Option<RuntimeError> = None;
        let mut waiting = || match check_stop(deadline, cancel, stop) {
            Ok(()) => true,
            Err(e) => {
                why = Some(e);
                false
            }
        };
        let mut resp = match http::read_head(&mut conn, &mut waiting) {
            Ok(r) => r,
            Err(e) => return Err(why.unwrap_or_else(|| transport(engine, format!("connection to the engine failed: {e}")))),
        };
        if resp.status != 200 {
            let mut text = String::new();
            loop {
                match resp.next_line() {
                    Ok(Next::Line(l)) => {
                        if text.len() + l.len() <= MAX_ERROR_BODY {
                            text.push_str(&l);
                        }
                    }
                    Ok(Next::Tick) => {}
                    Ok(Next::End) | Err(_) => break,
                }
                if check_stop(deadline, cancel, stop).is_err() {
                    break;
                }
            }
            return Err(status_error(engine, resp.status, &text));
        }
        if !stream {
            let mut text = String::new();
            loop {
                match resp.next_line() {
                    Ok(Next::Line(l)) => {
                        if text.len() + l.len() > MAX_BODY_BYTES {
                            return Err(transport(engine, "the answer is larger than the body bound"));
                        }
                        text.push_str(&l);
                    }
                    Ok(Next::Tick) => {}
                    Ok(Next::End) => break,
                    Err(e) => return Err(map_http_error(engine, e)),
                }
                check_stop(deadline, cancel, stop)?;
            }
            let v: Value = serde_json::from_str(&text).map_err(|e| transport(engine, format!("the answer is not valid JSON: {e}")))?;
            let mut answer = Answer::new();
            if let Some(msg) = v.pointer("/choices/0/message/content").and_then(Value::as_str) {
                answer.text = msg.to_owned();
            }
            if let Some(reason) = v.pointer("/choices/0/finish_reason").and_then(Value::as_str) {
                answer.finish_reason(reason);
            }
            if let Some(usage) = v.get("usage") {
                answer.usage(usage);
            }
            return Ok(answer);
        }
        let mut answer = Answer::new();
        loop {
            match resp.next_line() {
                Ok(Next::Tick) => {}
                Ok(Next::End) => break,
                Ok(Next::Line(line)) => {
                    let Some(data) = line.strip_prefix("data:").map(str::trim) else { continue };
                    if data == "[DONE]" {
                        break;
                    }
                    let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
                    if let Some(message) = v.pointer("/error/message").and_then(Value::as_str) {
                        return Err(engine_message(engine, message));
                    }
                    if let Some(reason) = v.pointer("/choices/0/finish_reason").and_then(Value::as_str) {
                        answer.finish_reason(reason);
                    }
                    if let Some(usage) = v.get("usage") {
                        answer.usage(usage);
                    }
                    if let Some(piece) = v.pointer("/choices/0/delta/content").and_then(Value::as_str)
                        && !piece.is_empty()
                    {
                        if answer.text.len() + piece.len() > MAX_TEXT_BYTES {
                            return Err(transport(engine, "the generated text is larger than the bound"));
                        }
                        answer.text.push_str(piece);
                        if let Some(cb) = partial.as_deref_mut() {
                            cb(piece);
                        }
                    }
                }
                Err(e) => return Err(map_http_error(engine, e)),
            }
            check_stop(deadline, cancel, stop)?;
        }
        Ok(answer)
    }

    fn response_of(request: &InferenceRequest, device: Device, answer: Answer, elapsed: Duration) -> InferenceResponse {
        InferenceResponse {
            job_id: request.job_id.clone(),
            output: InferenceOutput::Text { content: answer.text },
            finish_reason: answer.finish,
            usage: Some(InferenceUsage {
                input_tokens: answer.prompt_tokens,
                output_tokens: answer.completion_tokens,
                elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                peak_ram_bytes: None,
                peak_vram_bytes: None,
            }),
            device_used: Some(device_id(device)),
            device_requested: Some(request.device_preference.clone()),
            warnings: Vec::new(),
        }
    }
}

fn map_http_error(engine: OpenAiEngine, e: HttpError) -> RuntimeError {
    match e {
        HttpError::Io(ref io) if matches!(io.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted) => RuntimeError::Timeout,
        e => transport(engine, e),
    }
}

/// `GET /health` answered 200.
fn health_ok(endpoint: &Endpoint, key: &str) -> bool {
    let Ok(mut conn) = endpoint.connect() else { return false };
    if http::send_request(&mut conn, "GET", "/health", key, None).is_err() {
        return false;
    }
    let mut waiting = || true;
    match http::read_head(&mut conn, &mut waiting) {
        Ok(resp) => resp.status == 200,
        Err(_) => false,
    }
}

#[async_trait]
impl cfa4_ai_runtime_api::InferenceRuntime for OpenAiRuntime {
    async fn start(&self, config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
        config.validate()?;
        if !config.enabled {
            return Err(RuntimeError::RuntimeUnavailable);
        }
        self.config.validate().map_err(RuntimeError::StartupFailed)?;
        let mut inner = self.lock();
        if matches!(inner.state, RuntimeState::Ready) {
            return Ok(Self::health_of(self.engine(), &inner.state, &inner.model));
        }
        let starting = Self::transition(&inner.state, RuntimeState::Starting)?;
        inner.state = starting;
        // The engine process starts with the model (both engines name the model on the command
        // line), so `start` only makes the provider ready to load.
        inner.state = Self::transition(&inner.state, RuntimeState::Ready)?;
        Ok(Self::health_of(self.engine(), &inner.state, &inner.model))
    }

    async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
        let inner = self.lock();
        Ok(Self::health_of(self.engine(), &inner.state, &inner.model))
    }

    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
        Ok(vec![cpu_descriptor()])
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
        if !matches!(inner.state, RuntimeState::Ready) {
            return Err(RuntimeError::RuntimeUnavailable);
        }
        if inner.engine.is_some() {
            self.restarts.fetch_add(1, Ordering::Relaxed);
            if let Some(mut old) = inner.engine.take() {
                old.stop();
            }
            inner.model = None;
        }
        let started = Instant::now();
        let engine = self.spawn_engine(dir, device, &|| cancel.is_cancelled())?;
        inner.engine = Some(engine);
        inner.model = Some(LoadedModel { model_id: model_id.clone(), device });
        inner.last_load_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
        let provider_id = self.config.engine.provider_id().to_owned();
        Ok(ModelStatus {
            manifest: ModelManifest {
                id: model_id.clone(),
                display_name: model_id.clone(),
                local_path: dir.to_path_buf(),
                format: "safetensors".to_owned(),
                file_size_bytes: 0,
                sha256: None,
                source_uri: None,
                model_license: None,
                accepted_license: true,
                user_installed: true,
                runtime_compatibility: vec![provider_id],
                task_capabilities: vec!["text_generation".to_owned(), "chat_completion".to_owned()],
            },
            state: ModelState::Resident,
            estimate: None,
            resident_devices: vec![device_id(device)],
            last_error: None,
        })
    }

    async fn unload_model(&self, model_id: &ModelId) -> Result<(), RuntimeError> {
        let mut inner = self.lock();
        if inner.model.as_ref().is_some_and(|m| m.model_id != *model_id) {
            return Err(RuntimeError::InvalidRequest("another model is loaded".into()));
        }
        if let Some(mut engine) = inner.engine.take() {
            engine.stop();
        }
        inner.model = None;
        Ok(())
    }

    async fn submit(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        let inner = self.lock();
        let Some(loaded) = inner.model.clone() else {
            return Err(RuntimeError::ModelIntegrity("no model is loaded".into()));
        };
        let body = chat_body(&request, false)?;
        check_device(loaded.device, &request.device_preference)?;
        let Some(engine) = inner.engine.as_ref() else {
            return Err(RuntimeError::RuntimeUnavailable);
        };
        let deadline = Instant::now() + request.deadline_ms.map_or(Duration::from_secs(3600), Duration::from_millis);
        let stop = Arc::new(AtomicBool::new(false));
        self.register(&request.job_id, &stop);
        let started = Instant::now();
        let result = Self::run_chat(self.engine(), &engine.endpoint, &engine.key, &body, false, deadline, &cancel, &stop, None);
        self.clear(&request.job_id);
        let answer = result?;
        Ok(Self::response_of(&request, loaded.device, answer, started.elapsed()))
    }

    async fn submit_stream(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        {
            let inner = self.lock();
            if inner.engine.is_none() {
                return Err(RuntimeError::RuntimeUnavailable);
            }
            if inner.model.is_none() {
                return Err(RuntimeError::ModelIntegrity("no model is loaded".into()));
            }
        }
        let body = chat_body(&request, true)?;
        let (tx, rx) = tokio::sync::mpsc::channel(32);
        let engine_kind = self.engine();
        let inner = self.inner.clone();
        let active = self.active.clone();
        let request2 = request.clone();
        thread::spawn(move || {
            let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            let Some((loaded, endpoint, key)) = guard.model.clone().and_then(|m| {
                let engine = guard.engine.as_ref()?;
                Some((m, engine.endpoint.clone(), engine.key.clone()))
            }) else {
                let _ = tx.blocking_send(Err(RuntimeError::ModelIntegrity("no model is loaded".into())));
                return;
            };
            let deadline = Instant::now() + request2.deadline_ms.map_or(Duration::from_secs(3600), Duration::from_millis);
            let stop = Arc::new(AtomicBool::new(false));
            register_into(&active, &request2.job_id, &stop);
            let started = Instant::now();
            let mut send_failed = false;
            let result = {
                let tx2 = tx.clone();
                let mut on_partial = |piece: &str| {
                    if !send_failed && tx2.blocking_send(Ok(InferenceChunk::Text { delta: piece.to_owned() })).is_err() {
                        send_failed = true;
                    }
                };
                match check_device(loaded.device, &request2.device_preference) {
                    Ok(()) => Self::run_chat(engine_kind, &endpoint, &key, &body, true, deadline, &cancel, &stop, Some(&mut on_partial)),
                    Err(e) => Err(e),
                }
            };
            clear_from(&active, &request2.job_id);
            match result {
                Ok(answer) => {
                    let response = Self::response_of(&request2, loaded.device, answer, started.elapsed());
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

    async fn cancel_job(&self, job_id: &JobId) -> Result<(), RuntimeError> {
        if let Some((id, stop)) = self.active.lock().unwrap_or_else(PoisonError::into_inner).as_ref()
            && id == job_id
        {
            stop.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    async fn shutdown(&self) -> Result<(), RuntimeError> {
        let mut inner = self.lock();
        if let Some(mut engine) = inner.engine.take() {
            engine.stop();
        }
        inner.model = None;
        if matches!(inner.state, RuntimeState::Ready | RuntimeState::Degraded { .. }) {
            let stopping = Self::transition(&inner.state, RuntimeState::Stopping)?;
            inner.state = Self::transition(&stopping, RuntimeState::Stopped)?;
        }
        Ok(())
    }

    async fn metrics(&self) -> Result<RuntimeMetrics, RuntimeError> {
        let inner = self.lock();
        Ok(RuntimeMetrics { model_load_ms: inner.last_load_ms, restarts: self.restarts.load(Ordering::Relaxed), ..RuntimeMetrics::default() })
    }
}

fn register_into(active: &ActiveJob, job_id: &str, stop: &Arc<AtomicBool>) {
    *active.lock().unwrap_or_else(PoisonError::into_inner) = Some((job_id.to_owned(), stop.clone()));
}

fn clear_from(active: &ActiveJob, job_id: &str) {
    let mut slot = active.lock().unwrap_or_else(PoisonError::into_inner);
    if slot.as_ref().is_some_and(|(id, _)| id == job_id) {
        *slot = None;
    }
}

impl OpenAiRuntime {
    fn register(&self, job_id: &str, stop: &Arc<AtomicBool>) {
        register_into(&self.active, job_id, stop);
    }

    fn clear(&self, job_id: &str) {
        clear_from(&self.active, job_id);
    }
}

/// The vLLM provider factory: `llm-vllm`, text generation and chat over the OpenAI-compatible API.
#[derive(Debug, Clone)]
pub struct VllmFactory {
    config: OpenAiConfig,
}

impl VllmFactory {
    #[must_use]
    pub fn new(mut config: OpenAiConfig) -> Self {
        config.engine = OpenAiEngine::Vllm;
        Self { config }
    }
}

/// The SGLang provider factory: `llm-sglang`, text generation and chat over the OpenAI-compatible API.
#[derive(Debug, Clone)]
pub struct SglangFactory {
    config: OpenAiConfig,
}

impl SglangFactory {
    #[must_use]
    pub fn new(mut config: OpenAiConfig) -> Self {
        config.engine = OpenAiEngine::Sglang;
        Self { config }
    }
}

async fn probe(config: &OpenAiConfig) -> Result<ProviderProbe, RuntimeError> {
    let incompatibilities: Vec<String> = config.validate().err().into_iter().collect();
    Ok(ProviderProbe {
        available: incompatibilities.is_empty(),
        version: Some(adapter_version(config.engine)),
        backends: vec![BackendKind::Cpu, BackendKind::Cuda],
        devices: vec![cpu_descriptor()],
        incompatibilities,
    })
}

async fn create(config: &OpenAiConfig, runtime: RuntimeConfig) -> Result<Box<dyn cfa4_ai_runtime_api::InferenceRuntime>, RuntimeError> {
    runtime.validate()?;
    config.validate().map_err(RuntimeError::StartupFailed)?;
    Ok(Box::new(OpenAiRuntime::new(config.clone(), runtime)))
}

#[async_trait]
impl RuntimeProviderFactory for VllmFactory {
    fn provider_id(&self) -> &'static str {
        VLLM_PROVIDER_ID
    }

    fn supported_tasks(&self) -> Vec<InferenceTask> {
        vec![InferenceTask::TextGeneration, InferenceTask::ChatCompletion]
    }

    async fn probe(&self) -> Result<ProviderProbe, RuntimeError> {
        probe(&self.config).await
    }

    async fn create(&self, config: RuntimeConfig) -> Result<Box<dyn cfa4_ai_runtime_api::InferenceRuntime>, RuntimeError> {
        create(&self.config, config).await
    }
}

#[async_trait]
impl RuntimeProviderFactory for SglangFactory {
    fn provider_id(&self) -> &'static str {
        SGLANG_PROVIDER_ID
    }

    fn supported_tasks(&self) -> Vec<InferenceTask> {
        vec![InferenceTask::TextGeneration, InferenceTask::ChatCompletion]
    }

    async fn probe(&self) -> Result<ProviderProbe, RuntimeError> {
        probe(&self.config).await
    }

    async fn create(&self, config: RuntimeConfig) -> Result<Box<dyn cfa4_ai_runtime_api::InferenceRuntime>, RuntimeError> {
        create(&self.config, config).await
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
    }

    #[test]
    fn a_bad_configuration_is_a_reason_not_a_panic() {
        let cfg = OpenAiConfig::new(OpenAiEngine::Vllm, "/nonexistent/vllm", "/nonexistent/runtime");
        assert!(cfg.validate().is_err());
        let exe = std::env::current_exe().unwrap_or_default();
        let mut cfg = OpenAiConfig::new(OpenAiEngine::Vllm, exe, "/tmp");
        cfg.context = 0;
        assert!(cfg.validate().is_err());
        cfg.context = 8192;
        cfg.load_timeout = Duration::ZERO;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn factory_ids_and_tasks_are_the_two_engines() {
        let exe = std::env::current_exe().unwrap_or_default();
        let vllm = VllmFactory::new(OpenAiConfig::new(OpenAiEngine::Sglang, &exe, "/tmp"));
        assert_eq!(vllm.provider_id(), "llm-vllm", "the factory sets its own engine");
        let sglang = SglangFactory::new(OpenAiConfig::new(OpenAiEngine::Vllm, &exe, "/tmp"));
        assert_eq!(sglang.provider_id(), "llm-sglang");
        assert_eq!(sglang.supported_tasks(), vec![InferenceTask::TextGeneration, InferenceTask::ChatCompletion]);
    }

    #[test]
    fn the_request_body_carries_messages_and_options() {
        let request = InferenceRequest {
            job_id: "job-1".into(),
            model_id: "unused".into(),
            task: InferenceTask::ChatCompletion,
            input: InferenceInput::Text { prompt: "hello".into() },
            options: cfa4_ai_runtime_api::InferenceOptions {
                max_output_tokens: Some(16),
                temperature: Some(0.5),
                top_p: None,
                seed: Some(7),
                stop_sequences: vec!["END".into()],
                stream: false,
                structured_output_schema: None,
            },
            device_preference: DevicePreference::Auto,
            resource_policy: cfa4_ai_runtime_api::ResourcePolicy::Interactive,
            deadline_ms: None,
            trace_id: "t-1".into(),
        };
        let body: Value = serde_json::from_slice(&chat_body(&request, true).expect("body")).expect("json");
        assert_eq!(body["model"], json!("cfa4"));
        assert_eq!(body["stream"], json!(true));
        assert_eq!(body["stream_options"]["include_usage"], json!(true));
        assert_eq!(body["messages"][0]["content"], json!("hello"));
        assert_eq!(body["max_tokens"], json!(16));
        assert_eq!(body["stop"], json!(["END"]));
        let empty = InferenceRequest { input: InferenceInput::Text { prompt: String::new() }, ..request.clone() };
        assert!(chat_body(&empty, false).is_err());
        let structured =
            InferenceRequest { options: cfa4_ai_runtime_api::InferenceOptions { structured_output_schema: Some(json!({})), ..request.options }, ..request };
        assert!(chat_body(&structured, false).is_err());
    }

    #[test]
    fn status_errors_are_typed() {
        let oom = status_error(OpenAiEngine::Vllm, 500, r#"{"error":{"message":"CUDA out of memory"}}"#);
        assert!(matches!(oom, RuntimeError::ResourceRejected(_)), "{oom:?}");
        let bad = status_error(OpenAiEngine::Vllm, 400, r#"{"error":{"message":"bad model"}}"#);
        assert!(matches!(bad, RuntimeError::InvalidRequest(_)), "{bad:?}");
        let crash = status_error(OpenAiEngine::Sglang, 500, "boom");
        assert!(matches!(crash, RuntimeError::EngineCrashed(_)), "{crash:?}");
        assert!(crash.to_string().contains("SGLang"));
    }
}
