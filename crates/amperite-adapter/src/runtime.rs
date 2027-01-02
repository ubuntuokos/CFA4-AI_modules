//! The engine-agnostic runtime traits over [`Amperite`] (SZ4c).
//!
//! The service holds one model and needs it at start, so `load_model` starts a process for the
//! registered `.basalt` file and `unload_model` stops it. Inference is text and chat only. The
//! service answers any model name with its loaded model, so the id is checked here. Thinking is
//! switched off (`reasoning_effort: none`): the runtime contract has no place for it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use cfa4_ai_runtime_api::*;
use serde_json::{Value, json};
use tokio::sync::mpsc::{Sender, error::TrySendError};
use tokio_util::sync::CancellationToken;

use crate::{Amperite, AmperiteConfig, AmperiteError, http};

pub const PROVIDER_ID: &str = "amperite";
const COMPLETIONS: &str = "/v1/chat/completions";
const DEFAULT_DEADLINE: Duration = Duration::from_secs(600);
/// The measured service runs one slot; more jobs would only wait inside it.
const MAX_JOBS: usize = 8;

#[derive(Default)]
struct Inner {
    started: Option<RuntimeState>,
    loaded: Option<(ModelId, Amperite)>,
    /// Set while a load is starting the service; raising it ends that start.
    loading: Option<Arc<AtomicBool>>,
    jobs: HashMap<JobId, CancellationToken>,
}

impl Inner {
    /// Drops a service that has exited by itself and remembers why.
    fn reap(&mut self) {
        if let Some((_, service)) = self.loaded.as_mut()
            && let Err(e) = service.check_alive()
        {
            self.loaded = None;
            self.started = Some(RuntimeState::Failed { code: "exited".into(), message: e.to_string() });
        }
    }

    fn cancel_all(&mut self) {
        if let Some(flag) = &self.loading {
            flag.store(true, Ordering::SeqCst);
        }
        self.jobs.values().for_each(CancellationToken::cancel);
    }
}

pub struct AmperiteRuntime {
    /// `model` is replaced by the registered file at each load.
    config: AmperiteConfig,
    upstream_revision: String,
    registry: Arc<dyn ModelRegistry>,
    inner: Arc<Mutex<Inner>>,
}

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

fn internal(e: tokio::task::JoinError) -> RuntimeError {
    RuntimeError::Internal(e.to_string())
}

fn map_error(e: AmperiteError) -> RuntimeError {
    match e {
        AmperiteError::Cancelled => RuntimeError::Cancelled,
        AmperiteError::Timeout => RuntimeError::Timeout,
        AmperiteError::Exited(s) => RuntimeError::EngineCrashed(format!("the service process exited: {s}")),
        AmperiteError::Refused(401 | 403) => RuntimeError::SecurityRejected("the service refused the session key".into()),
        AmperiteError::Refused(400 | 422) => RuntimeError::InvalidRequest("the service refused the request".into()),
        AmperiteError::Refused(429 | 503) => RuntimeError::ResourceRejected("the service is busy".into()),
        AmperiteError::Supervisor(e) => RuntimeError::StartupFailed(e.to_string()),
        AmperiteError::LoadFailed(said) => load_error(said),
        other => RuntimeError::AdapterIncompatible(other.to_string()),
    }
}

/// Sorts the service's own words; no model or family name is looked at. What is not recognised
/// stays a plain startup failure with the text.
fn load_error(said: String) -> RuntimeError {
    let has = |any: &[&str]| any.iter().any(|s| said.contains(s));
    if has(&["no model adapter is registered", "this build left out", "missing general.architecture", "bad magic"]) {
        RuntimeError::ModelIncompatible(said)
    } else if has(&["no VRAM is left", "cannot allocate"]) {
        RuntimeError::ResourceRejected(said)
    } else if has(&[": missing", ": not this pack", ": truncated", ": not part 1", "(too short)"]) {
        RuntimeError::ModelIntegrity(said)
    } else {
        RuntimeError::StartupFailed(said)
    }
}

/// Thinking is off; a model that thinks anyway must not look like an empty success.
fn only_thinking() -> RuntimeError {
    RuntimeError::AdapterIncompatible("the answer holds only thinking text; this model does not switch thinking off".into())
}

fn thought(message: Option<&Value>) -> bool {
    message.is_some_and(|m| ["reasoning_content", "reasoning"].iter().any(|k| m[*k].as_str().is_some_and(|t| !t.is_empty())))
}

fn build_body(r: &InferenceRequest, stream: bool) -> Result<Vec<u8>, RuntimeError> {
    if !matches!(r.task, InferenceTask::TextGeneration | InferenceTask::ChatCompletion) {
        return Err(RuntimeError::ModelIncompatible(format!("task {:?} is not served by this adapter", r.task)));
    }
    let messages: Vec<Value> = match &r.input {
        InferenceInput::Text { prompt } => vec![json!({"role": "user", "content": prompt})],
        InferenceInput::Chat { messages } => messages.iter().map(|m| json!({"role": m.role, "content": m.content})).collect(),
        InferenceInput::LocalFiles { .. } | InferenceInput::Structured { .. } => {
            return Err(RuntimeError::ModelIncompatible("only text and chat inputs are mapped".into()));
        }
    };
    if messages.is_empty() {
        return Err(RuntimeError::InvalidRequest("no messages".into()));
    }
    let o = &r.options;
    if o.structured_output_schema.is_some() {
        return Err(RuntimeError::ModelIncompatible("structured output is not mapped".into()));
    }
    let mut body = json!({"model": r.model_id, "messages": messages, "stream": stream, "reasoning_effort": "none"});
    if stream {
        body["stream_options"] = json!({"include_usage": true});
    }
    if let Some(v) = o.max_output_tokens {
        body["max_tokens"] = json!(v);
    }
    if let Some(v) = o.temperature {
        body["temperature"] = json!(v);
    }
    if let Some(v) = o.top_p {
        body["top_p"] = json!(v);
    }
    if let Some(v) = o.seed {
        body["seed"] = json!(v);
    }
    if !o.stop_sequences.is_empty() {
        body["stop"] = json!(o.stop_sequences);
    }
    serde_json::to_vec(&body).map_err(|e| RuntimeError::Internal(e.to_string()))
}

fn finish(reason: Option<&str>) -> FinishReason {
    match reason {
        Some("length") => FinishReason::LengthLimit,
        Some("tool_calls") => FinishReason::ToolOrWorkflowBoundary,
        _ => FinishReason::Completed,
    }
}

fn usage(v: &Value, started: Instant) -> Option<InferenceUsage> {
    let u = v.get("usage").filter(|u| u.is_object())?;
    Some(InferenceUsage {
        input_tokens: u["prompt_tokens"].as_u64(),
        output_tokens: u["completion_tokens"].as_u64(),
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        peak_ram_bytes: None,
        peak_vram_bytes: None,
    })
}

/// Sends without blocking for good: a full channel still sees cancel and the deadline.
fn push(tx: &Sender<Result<InferenceChunk, RuntimeError>>, mut item: Result<InferenceChunk, RuntimeError>, stop: &dyn Fn() -> bool) -> bool {
    loop {
        match tx.try_send(item) {
            Ok(()) => return true,
            Err(TrySendError::Closed(_)) => return false,
            Err(TrySendError::Full(back)) => item = back,
        }
        if stop() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A job in flight; unregisters itself.
struct Job {
    inner: Arc<Mutex<Inner>>,
    id: JobId,
    token: CancellationToken,
    port: u16,
    key: String,
}

impl Job {
    /// A transport failure of a service that died is reported as a crash.
    fn error(&self, e: AmperiteError) -> RuntimeError {
        if matches!(e, AmperiteError::Transport(_) | AmperiteError::Protocol(_)) {
            std::thread::sleep(Duration::from_millis(200));
            let mut g = lock(&self.inner);
            g.reap();
            if g.loaded.is_none() {
                return RuntimeError::EngineCrashed("the service process exited".into());
            }
        }
        map_error(e)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        lock(&self.inner).jobs.remove(&self.id);
    }
}

impl AmperiteRuntime {
    /// `config.model` is not used: the model comes from the registry.
    pub fn new(config: AmperiteConfig, upstream_revision: String, registry: Arc<dyn ModelRegistry>) -> Self {
        Self { config, upstream_revision, registry, inner: Arc::default() }
    }

    fn health_of(&self, g: &Inner) -> Result<RuntimeHealth, RuntimeError> {
        let state = g.started.clone().ok_or(RuntimeError::RuntimeUnavailable)?;
        Ok(RuntimeHealth {
            state,
            version: RuntimeVersion {
                cfa4_adapter_version: env!("CARGO_PKG_VERSION").into(),
                upstream_magnitude_revision: self.upstream_revision.clone(),
                engine_abi: None,
                build_profile: "local".into(),
            },
            active_jobs: g.jobs.len(),
            resident_models: usize::from(g.loaded.is_some()),
            available_devices: self.devices(),
            warnings: Vec::new(),
        })
    }

    /// The GPUs the service is limited to; the `sm_86` gate is the provider's job (SZ4d).
    fn devices(&self) -> Vec<DeviceDescriptor> {
        self.config
            .gpu_ids
            .iter()
            .map(|id| DeviceDescriptor {
                id: id.clone(),
                backend: BackendKind::Cuda,
                name: id.clone(),
                vendor: Some("NVIDIA".into()),
                total_memory_bytes: None,
                available_memory_bytes: None,
                is_available: true,
                capability_tags: Vec::new(),
            })
            .collect()
    }

    /// Checks the request and registers the job against the loaded service.
    fn begin(&self, r: &InferenceRequest, cancel: &CancellationToken) -> Result<Job, RuntimeError> {
        let mut g = lock(&self.inner);
        g.reap();
        let Some((id, service)) = g.loaded.as_ref() else {
            return Err(RuntimeError::InvalidRequest("no model is loaded (call load_model first)".into()));
        };
        if *id != r.model_id {
            return Err(RuntimeError::InvalidRequest(format!("model {} is not loaded", r.model_id)));
        }
        let (port, key) = service.endpoint();
        if g.jobs.contains_key(&r.job_id) {
            return Err(RuntimeError::InvalidRequest(format!("job id already running: {}", r.job_id)));
        }
        if g.jobs.len() >= MAX_JOBS {
            return Err(RuntimeError::ResourceRejected("too many jobs in flight".into()));
        }
        let token = cancel.child_token();
        g.jobs.insert(r.job_id.clone(), token.clone());
        Ok(Job { inner: self.inner.clone(), id: r.job_id.clone(), token, port, key })
    }

    fn deadline(r: &InferenceRequest) -> Duration {
        r.deadline_ms.map_or(DEFAULT_DEADLINE, Duration::from_millis)
    }
}

#[async_trait]
impl InferenceRuntime for AmperiteRuntime {
    async fn start(&self, config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
        config.validate()?;
        if !config.enabled {
            return Err(RuntimeError::RuntimeUnavailable);
        }
        if self.config.gpu_ids.is_empty() {
            return Err(RuntimeError::ResourceRejected("no GPU selected".into()));
        }
        let mut g = lock(&self.inner);
        g.started = Some(RuntimeState::Ready);
        self.health_of(&g)
    }

    async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
        let mut g = lock(&self.inner);
        g.reap();
        self.health_of(&g)
    }

    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
        Ok(self.devices())
    }

    async fn load_model(&self, id: &ModelId, device: Option<DeviceId>, cancel: CancellationToken) -> Result<ModelStatus, RuntimeError> {
        if let Some(d) = &device
            && !self.config.gpu_ids.contains(d)
        {
            return Err(RuntimeError::InvalidRequest(format!("device {d} is not selected for this service")));
        }
        let mut status = self.registry.inspect(id).await?;
        match &status.state {
            ModelState::Ready | ModelState::Resident => {}
            ModelState::MissingFiles => return Err(RuntimeError::ModelIntegrity(format!("{id}: files missing"))),
            ModelState::HashMismatch => return Err(RuntimeError::ModelIntegrity(format!("{id}: hash mismatch"))),
            ModelState::LicensePending => return Err(RuntimeError::LicenseRequired(id.clone())),
            ModelState::Incompatible { reason } => return Err(RuntimeError::ModelIncompatible(reason.clone())),
            ModelState::ResourceInsufficient { reason } => return Err(RuntimeError::ResourceRejected(reason.clone())),
            other => return Err(RuntimeError::InvalidRequest(format!("model {id} is not ready ({other:?})"))),
        }
        if !status.manifest.format.eq_ignore_ascii_case("basalt") {
            return Err(RuntimeError::ModelIncompatible("only .basalt models are served".into()));
        }
        let flag = Arc::new(AtomicBool::new(cancel.is_cancelled()));
        {
            let mut g = lock(&self.inner);
            g.reap();
            if g.started.is_none() {
                return Err(RuntimeError::RuntimeUnavailable);
            }
            if g.loaded.is_some() || g.loading.is_some() {
                return Err(RuntimeError::ResourceRejected("at most one model may be loaded at once".into()));
            }
            g.loading = Some(flag.clone());
        }
        let mut config = self.config.clone();
        config.model = status.manifest.local_path.clone();
        let (inner, model, stop) = (self.inner.clone(), id.clone(), flag.clone());
        // The result is stored by the blocking task, so a dropped future leaves no stuck state.
        let mut task = tokio::task::spawn_blocking(move || {
            let started = Amperite::start(&config, &stop);
            let mut g = lock(&inner);
            g.loading = None;
            let service = started.map_err(map_error)?;
            if stop.load(Ordering::SeqCst) {
                return Err(RuntimeError::Cancelled);
            }
            g.started = Some(RuntimeState::Ready);
            g.loaded = Some((model, service));
            Ok(())
        });
        tokio::select! {
            done = &mut task => done.map_err(internal)??,
            () = cancel.cancelled() => {
                flag.store(true, Ordering::SeqCst);
                task.await.map_err(internal)??;
            }
        }
        status.state = ModelState::Resident;
        status.resident_devices = self.config.gpu_ids.clone();
        Ok(status)
    }

    async fn unload_model(&self, id: &ModelId) -> Result<(), RuntimeError> {
        let service = {
            let mut g = lock(&self.inner);
            if g.loaded.as_ref().is_none_or(|(m, _)| m != id) {
                return Err(RuntimeError::InvalidRequest(format!("model {id} is not loaded")));
            }
            g.cancel_all();
            g.loaded.take()
        };
        tokio::task::spawn_blocking(move || service.map(|(_, s)| s.stop())).await.map_err(internal)?;
        Ok(())
    }

    async fn submit(&self, r: InferenceRequest, cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        let body = build_body(&r, false)?;
        let job = self.begin(&r, &cancel)?;
        let (timeout, device_requested) = (Self::deadline(&r), Some(r.device_preference.clone()));
        let device_used = self.config.gpu_ids.first().cloned();
        tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let reply =
                http::request(job.port, "POST", COMPLETIONS, Some(&job.key), Some(&body), timeout, &|| job.token.is_cancelled()).map_err(|e| job.error(e))?;
            if reply.status != 200 {
                return Err(map_error(AmperiteError::Refused(reply.status)));
            }
            let v: Value = serde_json::from_slice(&reply.body).map_err(|e| RuntimeError::AdapterIncompatible(format!("completion body: {e}")))?;
            let choice = v.pointer("/choices/0").ok_or_else(|| RuntimeError::AdapterIncompatible("completion has no choices".into()))?;
            let content = choice.pointer("/message/content").and_then(Value::as_str).unwrap_or_default().to_string();
            if content.is_empty() && thought(choice.get("message")) {
                return Err(only_thinking());
            }
            Ok(InferenceResponse {
                job_id: job.id.clone(),
                output: InferenceOutput::Text { content },
                finish_reason: finish(choice["finish_reason"].as_str()),
                usage: usage(&v, started),
                device_used,
                device_requested,
                warnings: Vec::new(),
            })
        })
        .await
        .map_err(internal)?
    }

    async fn submit_stream(&self, r: InferenceRequest, cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        let body = build_body(&r, true)?;
        let job = self.begin(&r, &cancel)?;
        let timeout = Self::deadline(&r);
        let device_used = self.config.gpu_ids.first().cloned();
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let deadline = started.checked_add(timeout);
            let stop = || job.token.is_cancelled() || tx.is_closed() || deadline.is_some_and(|d| Instant::now() >= d);
            let (mut reason, mut used, mut done) = (None, None, false);
            let (mut answered, mut thinking) = (false, false);
            let result = http::lines(job.port, COMPLETIONS, &job.key, &body, timeout, &stop, &mut |line| {
                // Comments (keep-alive), blank lines and thinking deltas carry nothing for us.
                let Some(data) = line.strip_prefix("data:").map(str::trim) else { return Ok(true) };
                if data == "[DONE]" {
                    done = true;
                    return Ok(false);
                }
                let v: Value = serde_json::from_str(data).map_err(|e| AmperiteError::Protocol(format!("stream event: {e}")))?;
                used = usage(&v, started).or(used.take());
                let choice = v.pointer("/choices/0");
                thinking |= thought(choice.and_then(|c| c.get("delta")));
                if let Some(f) = choice.and_then(|c| c["finish_reason"].as_str()) {
                    reason = Some(finish(Some(f)));
                }
                Ok(match choice.and_then(|c| c.pointer("/delta/content")).and_then(Value::as_str) {
                    Some(t) if !t.is_empty() => {
                        answered = true;
                        push(&tx, Ok(InferenceChunk::Text { delta: t.into() }), &stop)
                    }
                    _ => true,
                })
            });
            let end = |finish_reason, usage| InferenceChunk::Final { finish_reason, usage, device_used: device_used.clone(), warnings: Vec::new() };
            let last = match result {
                _ if job.token.is_cancelled() => Ok(end(FinishReason::Cancelled, None)),
                Err(AmperiteError::Cancelled) if deadline.is_some_and(|d| Instant::now() >= d) => Err(RuntimeError::Timeout),
                Err(e) => Err(job.error(e)),
                Ok(()) if done && thinking && !answered => Err(only_thinking()),
                Ok(()) if done => Ok(end(reason.unwrap_or(FinishReason::Completed), used)),
                Ok(()) => return,
            };
            // The job is over before the caller sees the last item.
            drop(job);
            let _ = tx.blocking_send(last);
        });
        Ok(rx)
    }

    async fn cancel_job(&self, job_id: &JobId) -> Result<(), RuntimeError> {
        lock(&self.inner).jobs.get(job_id).map(CancellationToken::cancel).ok_or_else(|| RuntimeError::InvalidRequest(format!("no such job: {job_id}")))
    }

    async fn shutdown(&self) -> Result<(), RuntimeError> {
        let service = {
            let mut g = lock(&self.inner);
            g.cancel_all();
            g.started = None;
            g.loaded.take()
        };
        tokio::task::spawn_blocking(move || service.map(|(_, s)| s.stop())).await.map_err(internal)?;
        Ok(())
    }
}
