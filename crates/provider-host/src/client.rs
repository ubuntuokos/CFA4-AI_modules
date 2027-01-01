//! The engine's side: starting the host, asking it, and one endpoint behind [`InferenceRuntime`].

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use cfa4_ai_runtime_api::*;
use cfa4_provider::{ConsentSet, Delivery, EndpointClass, EndpointSet, FallbackChain, Retry};
use cfa4_runtime_supervisor::{ChildSpec, ManagedChild};
use tokio_util::sync::CancellationToken;

use crate::server::HostConfig;
use crate::wire::{ChatRequest, DiscoveredServer, EndpointInfo, Event, Health, Lines, MAX_EVENT, ModelInfo, Request, SOCKET_NAME, write_line};

const TICK: Duration = Duration::from_millis(50);
const START_TIMEOUT: Duration = Duration::from_secs(10);
const STREAM_BUFFER: usize = 64;

fn gone(e: impl std::fmt::Display) -> RuntimeError {
    RuntimeError::EngineCrashed(format!("provider host: {e}"))
}

/// The host process, stopped when this is dropped.
#[derive(Debug)]
pub struct HostProcess {
    child: ManagedChild,
    dir: PathBuf,
}

impl HostProcess {
    /// Starts `binary` with a new private directory under `runtime_dir` and waits for its socket.
    ///
    /// # Errors
    /// The host did not start; it refuses to run without its sandbox.
    pub fn spawn(binary: &Path, config: &HostConfig, runtime_dir: &Path) -> Result<Self, RuntimeError> {
        let failed = |e: String| RuntimeError::StartupFailed(format!("provider host: {e}"));
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = runtime_dir.join(format!("cfa4-provider-{}-{nanos:x}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|e| failed(format!("{}: {e}", dir.display())))?;
        let json = serde_json::to_string(config).map_err(|e| failed(e.to_string()))?;
        let spec = ChildSpec {
            binary: binary.to_path_buf(),
            args: vec!["--dir".into(), dir.clone().into_os_string(), "--config".into(), json.into()],
            env: Vec::new(),
            shutdown_timeout: Duration::from_secs(1),
        };
        let child = match ManagedChild::spawn(&spec) {
            Ok(c) => c,
            Err(e) => {
                let _ = fs::remove_dir_all(&dir);
                return Err(failed(e.to_string()));
            }
        };
        let mut host = Self { child, dir };
        let started = Instant::now();
        loop {
            if UnixStream::connect(host.socket()).is_ok() {
                return Ok(host);
            }
            if let Ok(Some(status)) = host.child.exit_status() {
                return Err(failed(format!("exited at start ({status})")));
            }
            if started.elapsed() > START_TIMEOUT {
                return Err(failed("did not open its socket".into()));
            }
            thread::sleep(TICK);
        }
    }

    #[must_use]
    pub fn socket(&self) -> PathBuf {
        self.dir.join(SOCKET_NAME)
    }
}

impl Drop for HostProcess {
    fn drop(&mut self) {
        self.child.kill_and_reap();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A running host. The calls block; each opens its own connection.
#[derive(Debug, Clone)]
pub struct ProviderHost {
    socket: PathBuf,
}

impl ProviderHost {
    #[must_use]
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self { socket: socket.into() }
    }

    /// Sends one request and hands every event to `on_event` until it returns a value. Dropping
    /// the connection (`stop` returns an error) cancels the request in the host.
    fn call<T>(
        &self,
        request: &Request,
        stop: &dyn Fn() -> Result<(), RuntimeError>,
        on_event: &mut dyn FnMut(Event) -> Result<Option<T>, RuntimeError>,
        on_delivery: &mut dyn FnMut(Option<Delivery>),
    ) -> Result<T, RuntimeError> {
        let stream = UnixStream::connect(&self.socket).map_err(gone)?;
        stream.set_read_timeout(Some(TICK)).map_err(gone)?;
        stream.set_write_timeout(Some(START_TIMEOUT)).map_err(gone)?;
        let mut writer = &stream;
        write_line(&mut writer, request).map_err(gone)?;
        let mut lines = Lines::new(&stream, MAX_EVENT);
        loop {
            stop()?;
            let mut why = None;
            let line = lines
                .next(&mut || match stop() {
                    Ok(()) => true,
                    Err(e) => {
                        why = Some(e);
                        false
                    }
                })
                .map_err(|e| why.take().unwrap_or_else(|| gone(e)))?;
            match serde_json::from_slice::<Event>(&line).map_err(gone)? {
                Event::Error { error, delivery } => {
                    on_delivery(delivery);
                    return Err(error);
                }
                event => {
                    if let Some(value) = on_event(event)? {
                        return Ok(value);
                    }
                }
            }
        }
    }

    fn ask<T>(&self, request: &Request, pick: impl Fn(Event) -> Option<T>) -> Result<T, RuntimeError> {
        let deadline = Instant::now() + Duration::from_secs(30);
        let stop = || if Instant::now() < deadline { Ok(()) } else { Err(RuntimeError::Timeout) };
        self.call(request, &stop, &mut |e| pick(e).map(Some).ok_or_else(|| gone("unexpected answer")), &mut |_| {})
    }

    /// # Errors
    /// The host is gone.
    pub fn endpoints(&self) -> Result<Vec<EndpointInfo>, RuntimeError> {
        self.ask(&Request::Endpoints, |e| if let Event::Endpoints { endpoints } = e { Some(endpoints) } else { None })
    }

    /// # Errors
    /// Unknown endpoint, or the host is gone.
    pub fn health(&self, endpoint: &str) -> Result<Health, RuntimeError> {
        self.ask(&Request::Health { endpoint: endpoint.to_owned() }, |e| if let Event::Health { health } = e { Some(health) } else { None })
    }

    /// # Errors
    /// Unknown endpoint, the server failed, or the host is gone.
    pub fn models(&self, endpoint: &str) -> Result<Vec<ModelInfo>, RuntimeError> {
        self.ask(&Request::Models { endpoint: endpoint.to_owned() }, |e| if let Event::Models { models } = e { Some(models) } else { None })
    }

    /// Asks the known local ports once. Adds nothing.
    ///
    /// # Errors
    /// The host is gone.
    pub fn discover(&self) -> Result<Vec<DiscoveredServer>, RuntimeError> {
        self.ask(&Request::Discover, |e| if let Event::Discovered { servers } = e { Some(servers) } else { None })
    }

    /// Runs one chat; `on_text` gets the pieces and returns `false` to stop.
    ///
    /// # Errors
    /// Refused by policy, failed, cancelled or timed out. Nothing is retried.
    pub fn chat(
        &self,
        request: ChatRequest,
        stop: &dyn Fn() -> Result<(), RuntimeError>,
        on_text: &mut dyn FnMut(String) -> bool,
    ) -> Result<(FinishReason, InferenceUsage), RuntimeError> {
        self.chat_once(request, stop, on_text, &mut |_| {})
    }

    fn chat_once(
        &self,
        request: ChatRequest,
        stop: &dyn Fn() -> Result<(), RuntimeError>,
        on_text: &mut dyn FnMut(String) -> bool,
        on_delivery: &mut dyn FnMut(Option<Delivery>),
    ) -> Result<(FinishReason, InferenceUsage), RuntimeError> {
        self.call(
            &Request::Chat(request),
            stop,
            &mut |event| match event {
                Event::Delta { text } => {
                    if on_text(text) {
                        Ok(None)
                    } else {
                        Err(RuntimeError::Cancelled)
                    }
                }
                Event::Done { finish, input_tokens, output_tokens, elapsed_ms } => {
                    Ok(Some((finish, InferenceUsage { input_tokens, output_tokens, elapsed_ms, peak_ram_bytes: None, peak_vram_bytes: None })))
                }
                _ => Err(gone("unexpected answer")),
            },
            on_delivery,
        )
    }

    /// [`ProviderHost::chat`], then the endpoints of the user's fallback order when the request
    /// did not run and the same data may go there. Nothing is sent again once text has arrived,
    /// or when it is not known whether the request ran.
    ///
    /// # Errors
    /// The last failure; `switches` tells which endpoints were tried.
    pub fn chat_with_fallback(
        &self,
        mut request: ChatRequest,
        policy: &FallbackPolicy<'_>,
        stop: &dyn Fn() -> Result<(), RuntimeError>,
        on_text: &mut dyn FnMut(String) -> bool,
        switches: &mut Vec<Switch>,
    ) -> Result<(FinishReason, InferenceUsage), RuntimeError> {
        let mut tried = vec![request.endpoint.clone()];
        loop {
            let mut started = false;
            let mut delivery = None;
            let outcome = self.chat_once(
                request.clone(),
                stop,
                &mut |text| {
                    started = true;
                    on_text(text)
                },
                &mut |d| delivery = d,
            );
            let error = match outcome {
                Ok(done) => return Ok(done),
                Err(error) => error,
            };
            if started || matches!(error, RuntimeError::Cancelled | RuntimeError::Timeout) {
                return Err(error);
            }
            let retry = Retry { delivery: delivery.unwrap_or(Delivery::Unknown), project: request.project.as_ref(), origins: &request.origins, tried: &tried };
            let Some(next) = policy.chain.next(&retry, policy.endpoints, policy.consents) else { return Err(error) };
            switches.push(Switch { from: request.endpoint.clone(), to: next.endpoint.clone(), model: next.model.clone(), reason: error.to_string() });
            tried.push(next.endpoint.clone());
            request.endpoint = next.endpoint.clone();
            request.model = next.model.clone();
        }
    }
}

/// The user's fallback order and what may go where.
#[derive(Debug, Clone, Copy)]
pub struct FallbackPolicy<'a> {
    pub chain: &'a FallbackChain,
    pub endpoints: &'a EndpointSet,
    pub consents: &'a ConsentSet,
}

/// One change of endpoint, to be shown and audited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    pub from: String,
    pub to: String,
    pub model: String,
    pub reason: String,
}

struct Inner {
    state: RuntimeState,
    model: Option<ModelId>,
}

/// One endpoint as an [`InferenceRuntime`]. The model id is the model's name on the server. The
/// server loads and places models itself, so devices and memory are unknown here.
pub struct ProviderRuntime {
    host: ProviderHost,
    endpoint: String,
    inner: Mutex<Inner>,
    jobs: Arc<Mutex<BTreeMap<JobId, Arc<AtomicBool>>>>,
}

/// Removes a job from the running set when it ends.
struct Job {
    jobs: Arc<Mutex<BTreeMap<JobId, Arc<AtomicBool>>>>,
    id: JobId,
    stop: Arc<AtomicBool>,
}

impl Job {
    fn check(&self, cancel: &CancellationToken) -> Result<(), RuntimeError> {
        if cancel.is_cancelled() || self.stop.load(Ordering::SeqCst) { Err(RuntimeError::Cancelled) } else { Ok(()) }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.id);
    }
}

fn version() -> RuntimeVersion {
    RuntimeVersion {
        cfa4_adapter_version: env!("CARGO_PKG_VERSION").to_owned(),
        upstream_magnitude_revision: "user-run local server (OpenAI-compatible HTTP API)".to_owned(),
        engine_abi: None,
        build_profile: "cfa4-provider-host".to_owned(),
    }
}

impl ProviderRuntime {
    #[must_use]
    pub fn new(host: ProviderHost, endpoint: impl Into<String>) -> Self {
        Self { host, endpoint: endpoint.into(), inner: Mutex::new(Inner { state: RuntimeState::Disabled, model: None }), jobs: Arc::default() }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn health_now(&self) -> RuntimeHealth {
        let inner = self.lock();
        RuntimeHealth {
            state: inner.state.clone(),
            version: version(),
            active_jobs: self.jobs.lock().unwrap_or_else(PoisonError::into_inner).len(),
            resident_models: 0,
            available_devices: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn prepare(&self, request: &InferenceRequest, stream: bool) -> Result<(ChatRequest, Job), RuntimeError> {
        let invalid = |why: &str| Err(RuntimeError::InvalidRequest(why.to_owned()));
        {
            let inner = self.lock();
            if inner.state != RuntimeState::Ready {
                return Err(RuntimeError::RuntimeUnavailable);
            }
            if inner.model.as_ref() != Some(&request.model_id) {
                return invalid("the model is not loaded");
            }
        }
        if !matches!(request.task, InferenceTask::TextGeneration | InferenceTask::ChatCompletion) {
            return invalid("a local server is used for text generation and chat only");
        }
        if request.options.structured_output_schema.is_some() {
            return invalid("a structured output schema is not passed to local servers");
        }
        if !matches!(request.device_preference, DevicePreference::Auto) {
            return Err(RuntimeError::DeviceUnavailable("a local server chooses its own device".into()));
        }
        let messages = match &request.input {
            InferenceInput::Text { prompt } if !prompt.is_empty() => vec![ChatMessage { role: "user".into(), content: prompt.clone() }],
            InferenceInput::Chat { messages } => messages.clone(),
            _ => return invalid("text or chat input is needed"),
        };
        let chat = ChatRequest {
            endpoint: self.endpoint.clone(),
            model: request.model_id.clone(),
            messages,
            max_tokens: request.options.max_output_tokens,
            temperature: request.options.temperature,
            top_p: request.options.top_p,
            seed: request.options.seed,
            stop: request.options.stop_sequences.clone(),
            stream,
            timeout_ms: request.deadline_ms,
            project: None,
            origins: Vec::new(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        if jobs.contains_key(&request.job_id) {
            return invalid("the job is already running");
        }
        jobs.insert(request.job_id.clone(), Arc::clone(&stop));
        Ok((chat, Job { jobs: Arc::clone(&self.jobs), id: request.job_id.clone(), stop }))
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, RuntimeError> + Send + 'static) -> Result<T, RuntimeError> {
    tokio::task::spawn_blocking(work).await.map_err(|e| RuntimeError::Internal(format!("provider task failed: {e}")))?
}

#[async_trait]
impl InferenceRuntime for ProviderRuntime {
    async fn start(&self, config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
        config.validate()?;
        if !config.enabled {
            return Err(RuntimeError::RuntimeUnavailable);
        }
        {
            let mut inner = self.lock();
            if inner.state != RuntimeState::Ready {
                let starting = inner.state.transition(RuntimeState::Starting)?;
                inner.state = starting.transition(RuntimeState::Ready)?;
            }
        }
        Ok(self.health_now())
    }

    async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
        let (host, endpoint) = (self.host.clone(), self.endpoint.clone());
        let server = blocking(move || host.health(&endpoint)).await;
        let mut health = self.health_now();
        match server {
            Ok(Health::Reachable) => {}
            Ok(Health::NeedsKey) => health.warnings.push("the server asks for a key".into()),
            Ok(Health::Unreachable) => health.warnings.push("the server is not reachable".into()),
            Err(e) => health.warnings.push(e.to_string()),
        }
        Ok(health)
    }

    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
        Ok(Vec::new())
    }

    async fn load_model(&self, model_id: &ModelId, device: Option<DeviceId>, cancel: CancellationToken) -> Result<ModelStatus, RuntimeError> {
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        if device.is_some() {
            return Err(RuntimeError::DeviceUnavailable("a local server chooses its own device".into()));
        }
        if self.lock().state != RuntimeState::Ready {
            return Err(RuntimeError::RuntimeUnavailable);
        }
        let (host, endpoint) = (self.host.clone(), self.endpoint.clone());
        let models = blocking(move || host.models(&endpoint)).await?;
        let info =
            models.into_iter().find(|m| &m.id == model_id).ok_or_else(|| RuntimeError::ModelIncompatible(format!("the server has no model `{model_id}`")))?;
        if info.class != EndpointClass::LocalServer {
            return Err(RuntimeError::SecurityRejected(format!("`{model_id}` is not a model on a declared local server")));
        }
        self.lock().model = Some(model_id.clone());
        Ok(ModelStatus {
            manifest: ModelManifest {
                id: model_id.clone(),
                display_name: model_id.clone(),
                local_path: PathBuf::new(),
                format: "local-server".to_owned(),
                file_size_bytes: 0,
                sha256: None,
                source_uri: None,
                model_license: None,
                accepted_license: false,
                user_installed: true,
                runtime_compatibility: Vec::new(),
                task_capabilities: vec!["text_generation".to_owned(), "chat_completion".to_owned()],
            },
            state: ModelState::Ready,
            estimate: None,
            resident_devices: Vec::new(),
            last_error: None,
        })
    }

    async fn unload_model(&self, model_id: &ModelId) -> Result<(), RuntimeError> {
        let mut inner = self.lock();
        if inner.model.as_ref() == Some(model_id) {
            inner.model = None;
        }
        Ok(())
    }

    async fn submit(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        let (chat, job) = self.prepare(&request, false)?;
        let host = self.host.clone();
        blocking(move || {
            let mut text = String::new();
            let (finish_reason, usage) = host.chat(chat, &|| job.check(&cancel), &mut |piece| {
                text.push_str(&piece);
                true
            })?;
            Ok(InferenceResponse {
                job_id: request.job_id,
                output: InferenceOutput::Text { content: text },
                finish_reason,
                usage: Some(usage),
                device_used: None,
                device_requested: Some(request.device_preference),
                warnings: Vec::new(),
            })
        })
        .await
    }

    async fn submit_stream(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        let (chat, job) = self.prepare(&request, true)?;
        let host = self.host.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(STREAM_BUFFER);
        tokio::task::spawn_blocking(move || {
            let stop = || if tx.is_closed() { Err(RuntimeError::Cancelled) } else { job.check(&cancel) };
            let end = host.chat(chat, &stop, &mut |delta| tx.blocking_send(Ok(InferenceChunk::Text { delta })).is_ok());
            let last = end.map(|(finish_reason, usage)| InferenceChunk::Final { finish_reason, usage: Some(usage), device_used: None, warnings: Vec::new() });
            // the job is over before the reader sees its end
            drop(job);
            let _ = tx.blocking_send(last);
        });
        Ok(rx)
    }

    async fn cancel_job(&self, job_id: &JobId) -> Result<(), RuntimeError> {
        if let Some(stop) = self.jobs.lock().unwrap_or_else(PoisonError::into_inner).get(job_id) {
            stop.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    async fn shutdown(&self) -> Result<(), RuntimeError> {
        for stop in self.jobs.lock().unwrap_or_else(PoisonError::into_inner).values() {
            stop.store(true, Ordering::SeqCst);
        }
        let mut inner = self.lock();
        inner.model = None;
        if inner.state == RuntimeState::Ready {
            let stopping = inner.state.transition(RuntimeState::Stopping)?;
            inner.state = stopping.transition(RuntimeState::Stopped)?;
        }
        Ok(())
    }
}
