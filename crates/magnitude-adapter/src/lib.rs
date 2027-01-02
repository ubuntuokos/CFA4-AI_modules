//! Magnitude adapter (plan F2/F4): the engine-agnostic runtime traits over the supervised
//! Magnitude service. Lifecycle, health, device probe (verified on the real service) and, in F4,
//! text/chat inference, streaming, cancellation and deadlines (verified against a fake service
//! only: Blocked on a real model). Model load/unload exist only with a registry attached
//! ([`MagnitudeRuntime::with_registry`]): they are an admission gate, not a weights warm-up
//! (Blocked on a real GGUF). Without a registry they return `AdapterIncompatible`.
//!
//! Project scope (plan 10.4, K-20, AC-18): with [`MagnitudeRuntime::with_project_scope`] the runtime
//! serves one project at a time. [`MagnitudeRuntime::switch_project`] cancels the jobs in flight,
//! drops the model admissions and stops the service process, so the prefix/KV cache inside the
//! service cannot outlive the project; the next `start` is a new process with a new token and a
//! data/cache directory of its own for that project. Verified against a fake service only.
//!
//! No upstream type leaves this crate; the service is reached only through the supervisor's
//! loopback origin and private token.

mod gate;
mod http;
mod infer;

/// Entry points for the coverage-guided fuzz target `magnitude_adapter_input` (AC-10). They run
/// the adapter's parsers over bytes that a misbehaving or replaced local service could send back:
/// the HTTP reply, the chunked body, stream events, the completion body and the hardware report.
/// Not part of the adapter's API; the parsers stay crate-private.
#[doc(hidden)]
pub mod fuzz_support {
    use crate::{http, infer, parse_devices};

    /// Whole HTTP reply, then the same bytes through the incremental chunk decoder in pieces
    /// whose sizes come from the first byte.
    pub fn http_reply(data: &[u8]) {
        let _ = http::parse(data);
        let piece = usize::from(data.first().copied().unwrap_or(1)).max(1);
        let mut dec = http::ChunkDecoder::default();
        let mut out = Vec::new();
        for part in data.chunks(piece) {
            if dec.feed(part, &mut out).is_err() || dec.done {
                break;
            }
        }
    }

    /// One stream event line and one completion body.
    pub fn inference_reply(data: &[u8]) {
        let _ = infer::parse_sse_line(&String::from_utf8_lossy(data), 0);
        let _ = infer::parse_completion(&"fuzz".into(), data, 0);
        let _ = infer::map_status(u16::from(data.first().copied().unwrap_or(0)) * 3, data);
    }

    /// The hardware report.
    pub fn hardware_report(data: &[u8]) {
        let _ = parse_devices(data);
    }
}

use std::{
    collections::HashMap,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use async_trait::async_trait;
use cfa4_ai_runtime_api::*;
pub use cfa4_runtime_supervisor::GpuAllowance;
use cfa4_runtime_supervisor::{RunningService, SupervisorConfig, SupervisorError, start};
use tokio_util::sync::CancellationToken;

pub const PROVIDER_ID: &str = "magnitude";
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);

/// Where the pinned service is installed (made by `scripts/dev/build-magnitude.sh`).
#[derive(Debug, Clone)]
pub struct MagnitudeInstall {
    /// `<installation>/installation.json`.
    pub installation: PathBuf,
    /// Private data directory for the service (becomes its `HOME`).
    pub data_dir: PathBuf,
    /// `CFA4_MAGNITUDE_GIT_COMMIT` of `packaging/magnitude-version.env`.
    pub upstream_revision: String,
}

impl MagnitudeInstall {
    fn binary(&self) -> Option<PathBuf> {
        Some(self.installation.parent()?.join("bin").join("magnitude-inference"))
    }
}

fn map_supervisor(e: SupervisorError) -> RuntimeError {
    match e {
        SupervisorError::Config(m) => RuntimeError::InvalidRequest(m),
        SupervisorError::StartupTimeout => RuntimeError::StartupFailed("startup timed out".into()),
        SupervisorError::BadReadyRecord(m) => RuntimeError::AdapterIncompatible(m),
        other => RuntimeError::StartupFailed(other.to_string()),
    }
}

fn not_yet(what: &str) -> RuntimeError {
    RuntimeError::AdapterIncompatible(format!("{what} is not implemented or verified yet (F3/F4)"))
}

fn register_job(jobs: &Mutex<HashMap<JobId, CancellationToken>>, id: &JobId, parent: &CancellationToken) -> Result<CancellationToken, RuntimeError> {
    let mut g = jobs.lock().unwrap_or_else(PoisonError::into_inner);
    if g.contains_key(id) {
        return Err(RuntimeError::InvalidRequest(format!("job id already running: {id}")));
    }
    if g.len() >= MAX_JOBS {
        return Err(RuntimeError::ResourceRejected("too many jobs in flight".into()));
    }
    let child = parent.child_token();
    g.insert(id.clone(), child.clone());
    Ok(child)
}

fn unregister_job(jobs: &Mutex<HashMap<JobId, CancellationToken>>, id: &JobId) {
    jobs.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
}

pub struct MagnitudeFactory {
    install: MagnitudeInstall,
}

impl MagnitudeFactory {
    pub fn new(install: MagnitudeInstall) -> Self {
        Self { install }
    }
}

#[async_trait]
impl RuntimeProviderFactory for MagnitudeFactory {
    fn provider_id(&self) -> &'static str {
        PROVIDER_ID
    }

    /// Only what F4 will verify; until then they are `Experimental` in the UI (AC-15).
    fn supported_tasks(&self) -> Vec<InferenceTask> {
        vec![InferenceTask::TextGeneration, InferenceTask::ChatCompletion]
    }

    async fn probe(&self) -> Result<ProviderProbe, RuntimeError> {
        let install = self.install.clone();
        tokio::task::spawn_blocking(move || probe_blocking(&install)).await.map_err(|e| RuntimeError::Internal(e.to_string()))?
    }

    async fn create(&self, config: RuntimeConfig) -> Result<Box<dyn InferenceRuntime>, RuntimeError> {
        config.validate()?;
        Ok(Box::new(MagnitudeRuntime::new(self.install.clone())))
    }
}

fn probe_blocking(install: &MagnitudeInstall) -> Result<ProviderProbe, RuntimeError> {
    let missing = |why: String| ProviderProbe { available: false, version: None, backends: Vec::new(), devices: Vec::new(), incompatibilities: vec![why] };
    let Some(bin) = install.binary().filter(|b| b.is_file()) else {
        return Ok(missing("the Magnitude service is not installed".into()));
    };
    let out = Command::new(&bin)
        .args(["version", "--json"])
        .env_clear()
        .env("LD_LIBRARY_PATH", "")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| RuntimeError::StartupFailed(e.to_string()))?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| RuntimeError::AdapterIncompatible(format!("identity probe: {e}")))?;
    let api = v.get("api_version").and_then(|x| x.as_u64());
    if api != Some(u64::from(cfa4_runtime_supervisor::SUPPORTED_API_VERSION)) {
        return Ok(missing(format!("service API version {api:?} is not supported")));
    }
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    Ok(ProviderProbe {
        available: true,
        version: Some(RuntimeVersion {
            cfa4_adapter_version: env!("CARGO_PKG_VERSION").into(),
            upstream_magnitude_revision: install.upstream_revision.clone(),
            engine_abi: Some(text("native_build")),
            build_profile: text("profile"),
        }),
        backends: vec![BackendKind::Cpu],
        devices: Vec::new(),
        incompatibilities: Vec::new(),
    })
}

/// Maps the service's `GET /api/v1/hardware` body to CFA4 device descriptors.
pub fn parse_devices(body: &[u8]) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|e| RuntimeError::AdapterIncompatible(format!("hardware body: {e}")))?;
    let mut out = Vec::new();
    let physical = v.get("physical_devices").and_then(|x| x.as_array()).map(Vec::as_slice).unwrap_or_default();
    for dev in physical {
        let execs = dev.get("executors").and_then(|x| x.as_array()).map(Vec::as_slice).unwrap_or_default();
        for e in execs {
            let s = |k: &str| e.get(k).and_then(|x| x.as_str());
            let (Some(id), Some(name)) = (s("id"), s("name")) else { continue };
            let backend = match s("backend") {
                Some("cpu") => BackendKind::Cpu,
                Some("cuda") => BackendKind::Cuda,
                Some("vulkan") => BackendKind::Vulkan,
                Some("rocm" | "hip") => BackendKind::Rocm,
                Some("metal") => BackendKind::Metal,
                Some(other) => BackendKind::Other { name: other.into() },
                None => continue,
            };
            let avail = e.get("availability");
            let available = avail.and_then(|a| a.get("type")).and_then(|t| t.as_str()) == Some("available");
            let capacity = avail.and_then(|a| a.get("stable_capacity_bytes")).and_then(|c| c.as_u64());
            out.push(DeviceDescriptor {
                id: id.into(),
                backend,
                name: name.into(),
                vendor: None,
                total_memory_bytes: capacity,
                available_memory_bytes: None,
                is_available: available,
                capability_tags: Vec::new(),
            });
        }
    }
    Ok(out)
}

pub struct MagnitudeRuntime {
    install: MagnitudeInstall,
    inner: Arc<Mutex<Inner>>,
    /// Cancellation handles of the jobs in flight (for `cancel_job`).
    jobs: Arc<Mutex<HashMap<JobId, CancellationToken>>>,
    /// Model admission gate; `None` until [`MagnitudeRuntime::with_registry`] (then model
    /// load/unload stay `AdapterIncompatible` and submit is not gated).
    gate: Option<Arc<gate::Gate>>,
    /// `None` leaves the GPU choice to the service.
    gpus: Option<GpuAllowance>,
}

/// Default overall deadline when the request names none.
const DEFAULT_DEADLINE: Duration = Duration::from_secs(600);
/// Most jobs in flight at once in the adapter (the Job Manager limits are stricter).
const MAX_JOBS: usize = 64;

struct Inner {
    state: RuntimeState,
    service: Option<RunningService>,
    version: Option<RuntimeVersion>,
    /// Project scope on: a project must be bound before the service may start.
    scoped: bool,
    project: Option<String>,
}

/// Longest project id (bytes); the id names the project's private data directory.
const MAX_PROJECT_ID_BYTES: usize = 64;

/// What [`MagnitudeRuntime::switch_project`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSwitch {
    /// The project that was bound before (`None` if none was).
    pub previous: Option<String>,
    /// A running service process was stopped. The caller starts a new one with `start`.
    pub stopped_instance: bool,
}

fn validate_project_id(id: &str) -> Result<(), RuntimeError> {
    if id.is_empty() || id.len() > MAX_PROJECT_ID_BYTES || id.chars().any(char::is_control) {
        return Err(RuntimeError::InvalidRequest(format!("project id must be 1..={MAX_PROJECT_ID_BYTES} bytes without control characters")));
    }
    Ok(())
}

/// The project's own data directory (it becomes the service `HOME`; the cache lives below it).
/// Hex-encoded, so no id can name a path outside `projects/` or collide with another id.
fn project_data_dir(base: &std::path::Path, project: &str) -> PathBuf {
    let hex: String = project.bytes().map(|b| format!("{b:02x}")).collect();
    base.join("projects").join(format!("p-{hex}"))
}

impl MagnitudeRuntime {
    pub fn new(install: MagnitudeInstall) -> Self {
        let state = if install.binary().is_some_and(|b| b.is_file()) { RuntimeState::Disabled } else { RuntimeState::NotInstalled };
        Self {
            install,
            inner: Arc::new(Mutex::new(Inner { state, service: None, version: None, scoped: false, project: None })),
            jobs: Arc::new(Mutex::new(HashMap::new())),
            gate: None,
            gpus: None,
        }
    }

    /// Limits the service to these GPUs (CFA4-VRAMSHARE-001 26.4).
    #[must_use]
    pub fn with_gpus(mut self, gpus: GpuAllowance) -> Self {
        self.gpus = Some(gpus);
        self
    }

    /// Same runtime with the model gate on: `load_model` admits only models the registry says are
    /// ready, and `submit` refuses models that were not admitted.
    #[must_use]
    pub fn with_registry(mut self, registry: Arc<dyn ModelRegistry>) -> Self {
        self.gate = Some(Arc::new(gate::Gate::new(registry)));
        self
    }

    /// Turns the project scope on (plan 10.4 / AC-18): `start` then needs a project bound with
    /// [`switch_project`](Self::switch_project), and the service gets that project's own data and
    /// cache directory. Off by default, so existing callers are unchanged.
    #[must_use]
    pub fn with_project_scope(self) -> Self {
        Self::lock(&self.inner).scoped = true;
        self
    }

    /// The bound project, if any.
    pub fn current_project(&self) -> Option<String> {
        Self::lock(&self.inner).project.clone()
    }

    /// Binds `project`. Switching to another project cancels the jobs in flight, drops the model
    /// admissions and stops the service process (its cache dies with it); binding the same project
    /// again changes nothing. The service is **not** restarted here: the caller calls `start`
    /// when it wants the new project's instance.
    pub async fn switch_project(&self, project: &str) -> Result<ProjectSwitch, RuntimeError> {
        validate_project_id(project)?;
        let (previous, service) = {
            let mut g = Self::lock(&self.inner);
            if g.project.as_deref() == Some(project) {
                return Ok(ProjectSwitch { previous: g.project.clone(), stopped_instance: false });
            }
            // Bind and take the service in one step, so no `start` can slip in between.
            let previous = g.project.replace(project.to_string());
            if matches!(g.state, RuntimeState::Ready | RuntimeState::Degraded { .. }) {
                g.state = g.state.transition(RuntimeState::Stopping)?;
            }
            (previous, g.service.take())
        };
        for token in self.jobs.lock().unwrap_or_else(PoisonError::into_inner).values() {
            token.cancel();
        }
        if let Some(g) = &self.gate {
            g.clear();
        }
        let stopped_instance = service.is_some();
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            if let Some(mut s) = service {
                s.shutdown();
            }
            let mut g = Self::lock(&inner);
            if matches!(g.state, RuntimeState::Stopping) {
                g.state = g.state.transition(RuntimeState::Stopped)?;
            }
            Ok::<(), RuntimeError>(())
        })
        .await
        .map_err(|e| RuntimeError::Internal(e.to_string()))??;
        Ok(ProjectSwitch { previous, stopped_instance })
    }

    fn lock(inner: &Mutex<Inner>) -> std::sync::MutexGuard<'_, Inner> {
        inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn health_of(g: &mut Inner, devices: Vec<DeviceDescriptor>) -> Result<RuntimeHealth, RuntimeError> {
        let version = g.version.clone().ok_or(RuntimeError::RuntimeUnavailable)?;
        Ok(RuntimeHealth { state: g.state.clone(), version, active_jobs: 0, resident_models: 0, available_devices: devices, warnings: Vec::new() })
    }

    /// A blocking call against the running service; a dead process marks the runtime `Failed`.
    fn with_service<T>(inner: &Mutex<Inner>, f: impl FnOnce(&str, &str) -> Result<T, RuntimeError>) -> Result<T, RuntimeError> {
        let (origin, token) = {
            let mut g = Self::lock(inner);
            let alive = match g.service.as_mut() {
                Some(s) => s.is_alive().unwrap_or(false),
                None => return Err(RuntimeError::RuntimeUnavailable),
            };
            // AC-10: a service that holds a non-loopback socket is stopped before the next call.
            let egress = match g.service.as_mut() {
                Some(s) if alive => s.enforce_egress(),
                _ => Ok(()),
            };
            if let Err(SupervisorError::EgressViolation(what)) = egress {
                g.service = None;
                g.state = RuntimeState::Failed { code: "egress_violation".into(), message: what.clone() };
                return Err(RuntimeError::SecurityRejected(format!("the service was stopped: {what}")));
            }
            if !alive {
                g.service = None;
                g.state = RuntimeState::Failed { code: "exited".into(), message: "the service process exited".into() };
                return Err(RuntimeError::EngineCrashed("the service process exited".into()));
            }
            let s = g.service.as_ref().ok_or(RuntimeError::RuntimeUnavailable)?;
            (s.origin().to_string(), s.token().expose().to_string())
        };
        f(&origin, &token)
    }
}

#[async_trait]
impl InferenceRuntime for MagnitudeRuntime {
    async fn start(&self, config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
        config.validate()?;
        if !config.enabled {
            return Err(RuntimeError::RuntimeUnavailable);
        }
        if let Some(g) = &self.gate {
            g.set_max_resident(config.max_resident_models);
        }
        let inner = self.inner.clone();
        let install = self.install.clone();
        let gpus = self.gpus.clone();
        tokio::task::spawn_blocking(move || {
            let bin = install.binary().ok_or(RuntimeError::RuntimeUnavailable)?;
            let data_dir = {
                let mut g = Self::lock(&inner);
                let data_dir = match (g.scoped, g.project.as_deref()) {
                    (true, Some(p)) => project_data_dir(&install.data_dir, p),
                    (true, None) => return Err(RuntimeError::InvalidRequest("project scope is on but no project is bound (call switch_project first)".into())),
                    (false, _) => install.data_dir.clone(),
                };
                g.state = g.state.transition(RuntimeState::Starting)?;
                data_dir
            };
            let cfg = SupervisorConfig {
                installation: install.installation.clone(),
                data_dir,
                instance_id: "cfa4".into(),
                startup_timeout: config.startup_timeout,
                shutdown_timeout: config.shutdown_timeout,
                gpus,
            };
            match start(&bin, &cfg) {
                Ok(service) => {
                    let mut g = Self::lock(&inner);
                    g.version = Some(RuntimeVersion {
                        cfa4_adapter_version: env!("CARGO_PKG_VERSION").into(),
                        upstream_magnitude_revision: install.upstream_revision.clone(),
                        engine_abi: Some(service.native_build().to_string()),
                        build_profile: "release".into(),
                    });
                    g.service = Some(service);
                    g.state = g.state.transition(RuntimeState::Ready)?;
                    Self::health_of(&mut g, Vec::new())
                }
                Err(e) => {
                    let mut g = Self::lock(&inner);
                    g.state = g.state.transition(RuntimeState::Failed { code: "startup".into(), message: e.to_string() })?;
                    Err(map_supervisor(e))
                }
            }
        })
        .await
        .map_err(|e| RuntimeError::Internal(e.to_string()))?
    }

    async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            if Self::lock(&inner).service.is_some() {
                let reply = Self::with_service(&inner, |o, _| http::get(o, "/health", None, HTTP_TIMEOUT));
                if let Err(RuntimeError::EngineCrashed(_)) = &reply {
                    // state already moved to Failed by with_service
                } else if !matches!(&reply, Ok(r) if r.status == 200) {
                    let mut g = Self::lock(&inner);
                    if matches!(g.state, RuntimeState::Ready) {
                        g.state = g.state.transition(RuntimeState::Degraded { reason: "health check failed".into() })?;
                    }
                } else {
                    let mut g = Self::lock(&inner);
                    if matches!(g.state, RuntimeState::Degraded { .. }) {
                        g.state = g.state.transition(RuntimeState::Ready)?;
                    }
                }
            }
            let mut g = Self::lock(&inner);
            Self::health_of(&mut g, Vec::new())
        })
        .await
        .map_err(|e| RuntimeError::Internal(e.to_string()))?
    }

    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            let r = Self::with_service(&inner, |o, t| http::get(o, "/api/v1/hardware", Some(t), HTTP_TIMEOUT))?;
            if r.status != 200 {
                return Err(RuntimeError::AdapterIncompatible(format!("hardware endpoint answered {}", r.status)));
            }
            parse_devices(&r.body)
        })
        .await
        .map_err(|e| RuntimeError::Internal(e.to_string()))?
    }

    async fn load_model(&self, m: &ModelId, device: Option<DeviceId>, cancel: CancellationToken) -> Result<ModelStatus, RuntimeError> {
        let Some(g) = &self.gate else { return Err(not_yet("model loading (no model registry attached)")) };
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        if !matches!(Self::lock(&self.inner).state, RuntimeState::Ready) {
            return Err(RuntimeError::RuntimeUnavailable);
        }
        g.admit(m, device.as_ref()).await
    }

    async fn unload_model(&self, m: &ModelId) -> Result<(), RuntimeError> {
        match &self.gate {
            Some(g) => g.release(m),
            None => Err(not_yet("model unloading (no model registry attached)")),
        }
    }

    async fn submit(&self, r: InferenceRequest, cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        let body = infer::build_body(&r, false)?;
        if let Some(g) = &self.gate {
            g.require_admitted(&r.model_id)?;
        }
        let (inner, jobs) = (self.inner.clone(), self.jobs.clone());
        let child = register_job(&jobs, &r.job_id, &cancel)?;
        let (job_id, deadline) = (r.job_id.clone(), r.deadline_ms.map_or(DEFAULT_DEADLINE, Duration::from_millis));
        let out = tokio::task::spawn_blocking(move || {
            let started = std::time::Instant::now();
            let mut reply = Vec::new();
            let status = Self::with_service(&inner, |o, t| {
                http::post_json(o, infer::COMPLETIONS_PATH, t, &body, deadline, &child, |b| {
                    reply.extend_from_slice(b);
                    Ok(())
                })
            })?;
            if status != 200 {
                return Err(infer::map_status(status, &reply));
            }
            infer::parse_completion(&job_id, &reply, u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX))
        })
        .await
        .map_err(|e| RuntimeError::Internal(e.to_string()))?;
        unregister_job(&jobs, &r.job_id);
        out
    }

    async fn submit_stream(&self, r: InferenceRequest, cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        let body = infer::build_body(&r, true)?;
        if let Some(g) = &self.gate {
            g.require_admitted(&r.model_id)?;
        }
        let (inner, jobs) = (self.inner.clone(), self.jobs.clone());
        let child = register_job(&jobs, &r.job_id, &cancel)?;
        let deadline = r.deadline_ms.map_or(DEFAULT_DEADLINE, Duration::from_millis);
        let job_id = r.job_id.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(32);
        tokio::task::spawn_blocking(move || {
            let started = std::time::Instant::now();
            let elapsed = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let mut pending = String::new();
            let mut err_body = Vec::new();
            let mut final_sent = false;
            let mut failure: Option<RuntimeError> = None;
            let res = Self::with_service(&inner, |o, t| {
                http::post_json(o, infer::COMPLETIONS_PATH, t, &body, deadline, &child, |b| {
                    if err_body.len() < 4096 {
                        err_body.extend_from_slice(b);
                    }
                    pending.push_str(&String::from_utf8_lossy(b));
                    while let Some(eol) = pending.find('\n') {
                        let line: String = pending.drain(..=eol).collect();
                        match infer::parse_sse_line(line.trim_end(), elapsed()) {
                            Ok(infer::Sse::Delta(delta)) => {
                                if tx.blocking_send(Ok(InferenceChunk::Text { delta })).is_err() {
                                    return Err(RuntimeError::Cancelled);
                                }
                            }
                            Ok(infer::Sse::Finish { reason, usage }) => {
                                final_sent = true;
                                let _ = tx.blocking_send(Ok(InferenceChunk::Final { finish_reason: reason, usage, device_used: None, warnings: Vec::new() }));
                            }
                            Ok(infer::Sse::Done | infer::Sse::Ignore) => {}
                            Err(e) => {
                                failure = Some(e.clone());
                                return Err(e);
                            }
                        }
                    }
                    Ok(())
                })
            });
            let end = match res {
                Ok(200) if failure.is_none() => None,
                Ok(200) => failure,
                Ok(status) => Some(infer::map_status(status, &err_body)),
                Err(e) => Some(e),
            };
            match end {
                None if final_sent => {}
                None => {
                    let _ = tx.blocking_send(Err(RuntimeError::AdapterIncompatible("stream ended without a finish event".into())));
                }
                Some(RuntimeError::Cancelled) => {
                    let _ = tx.blocking_send(Ok(InferenceChunk::Final {
                        finish_reason: FinishReason::Cancelled,
                        usage: None,
                        device_used: None,
                        warnings: Vec::new(),
                    }));
                }
                Some(e) => {
                    let _ = tx.blocking_send(Err(e));
                }
            }
            unregister_job(&jobs, &job_id);
        });
        Ok(rx)
    }

    async fn cancel_job(&self, j: &JobId) -> Result<(), RuntimeError> {
        let token = self.jobs.lock().unwrap_or_else(PoisonError::into_inner).get(j).cloned();
        match token {
            Some(t) => {
                t.cancel();
                Ok(())
            }
            None => Err(RuntimeError::InvalidRequest(format!("unknown or finished job: {j}"))),
        }
    }

    async fn shutdown(&self) -> Result<(), RuntimeError> {
        if let Some(g) = &self.gate {
            g.clear();
        }
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            let service = {
                let mut g = Self::lock(&inner);
                if matches!(g.state, RuntimeState::Ready | RuntimeState::Degraded { .. }) {
                    g.state = g.state.transition(RuntimeState::Stopping)?;
                }
                g.service.take()
            };
            if let Some(mut s) = service {
                s.shutdown();
            }
            let mut g = Self::lock(&inner);
            if matches!(g.state, RuntimeState::Stopping) {
                g.state = g.state.transition(RuntimeState::Stopped)?;
            }
            Ok(())
        })
        .await
        .map_err(|e| RuntimeError::Internal(e.to_string()))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shape captured from the real pinned service on a CPU-only host (2026-12-11).
    const HARDWARE: &str = r#"{"physical_devices":[{"id":"host","kind":"cpu","executors":[{"id":"host-cpu","backend":"cpu","name":"Host CPU (x86_64)","availability":{"type":"available","stable_capacity_bytes":14338379776}}]}]}"#;

    #[test]
    fn maps_the_real_hardware_shape() {
        let d = parse_devices(HARDWARE.as_bytes()).unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].id, "host-cpu");
        assert_eq!(d[0].backend, BackendKind::Cpu);
        assert!(d[0].is_available);
        assert_eq!(d[0].total_memory_bytes, Some(14_338_379_776));
    }

    #[test]
    fn unknown_backends_and_unavailable_devices_are_kept_honest() {
        let body = r#"{"physical_devices":[{"executors":[
          {"id":"g0","backend":"vulkan","name":"GPU","availability":{"type":"unavailable"}},
          {"id":"x","backend":"weird","name":"X","availability":{"type":"available"}},
          {"backend":"cpu"}, {"id":"n"}]}]}"#;
        let d = parse_devices(body.as_bytes()).unwrap();
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].backend, BackendKind::Vulkan);
        assert!(!d[0].is_available);
        assert_eq!(d[1].backend, BackendKind::Other { name: "weird".into() });
        assert!(parse_devices(b"not json").is_err());
        assert!(parse_devices(b"{}").unwrap().is_empty());
    }

    #[tokio::test]
    async fn without_an_installation_the_provider_says_so_and_does_not_start() {
        let install = MagnitudeInstall {
            installation: std::env::temp_dir().join("cfa4-none/installation.json"),
            data_dir: std::env::temp_dir().join("cfa4-none-data"),
            upstream_revision: "x".into(),
        };
        let f = MagnitudeFactory::new(install.clone());
        let p = f.probe().await.unwrap();
        assert!(!p.available && !p.incompatibilities.is_empty());
        let rt = MagnitudeRuntime::new(install);
        let cfg = RuntimeConfig {
            enabled: true,
            allowed_backends: vec![BackendKind::Cpu],
            default_device: None,
            max_parallel_jobs: 1,
            max_resident_models: 1,
            memory_reserve_percent: 10,
            allow_cpu_fallback: true,
            local_only: true,
            startup_timeout: Duration::from_secs(1),
            shutdown_timeout: Duration::from_secs(1),
        };
        // NotInstalled cannot go to Starting: the state machine refuses.
        assert!(rt.start(cfg).await.is_err());
        assert!(matches!(rt.load_model(&"m".into(), None, CancellationToken::new()).await, Err(RuntimeError::AdapterIncompatible(_))));
        assert!(matches!(rt.health().await, Err(RuntimeError::RuntimeUnavailable)));
    }
}
