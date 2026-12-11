//! Magnitude adapter (plan F2): the engine-agnostic runtime traits over the supervised
//! Magnitude service. Lifecycle, health and device probe only. Model load, inference and
//! streaming return `AdapterIncompatible` until F3/F4 implement and verify them: nothing here
//! claims a capability it has not shown.
//!
//! No upstream type leaves this crate; the service is reached only through the supervisor's
//! loopback origin and private token.

mod http;

use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use async_trait::async_trait;
use cfa4_ai_runtime_api::*;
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
}

struct Inner {
    state: RuntimeState,
    service: Option<RunningService>,
    version: Option<RuntimeVersion>,
}

impl MagnitudeRuntime {
    pub fn new(install: MagnitudeInstall) -> Self {
        let state = if install.binary().is_some_and(|b| b.is_file()) { RuntimeState::Disabled } else { RuntimeState::NotInstalled };
        Self { install, inner: Arc::new(Mutex::new(Inner { state, service: None, version: None })) }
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
        let inner = self.inner.clone();
        let install = self.install.clone();
        tokio::task::spawn_blocking(move || {
            let bin = install.binary().ok_or(RuntimeError::RuntimeUnavailable)?;
            {
                let mut g = Self::lock(&inner);
                g.state = g.state.transition(RuntimeState::Starting)?;
            }
            let cfg = SupervisorConfig {
                installation: install.installation.clone(),
                data_dir: install.data_dir.clone(),
                instance_id: "cfa4".into(),
                startup_timeout: config.startup_timeout,
                shutdown_timeout: config.shutdown_timeout,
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

    async fn load_model(&self, _m: &ModelId, _d: Option<DeviceId>, _c: CancellationToken) -> Result<ModelStatus, RuntimeError> {
        Err(not_yet("model loading"))
    }

    async fn unload_model(&self, _m: &ModelId) -> Result<(), RuntimeError> {
        Err(not_yet("model unloading"))
    }

    async fn submit(&self, _r: InferenceRequest, _c: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        Err(not_yet("inference"))
    }

    async fn submit_stream(&self, _r: InferenceRequest, _c: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        Err(not_yet("streaming inference"))
    }

    async fn cancel_job(&self, _j: &JobId) -> Result<(), RuntimeError> {
        Err(not_yet("job cancellation"))
    }

    async fn shutdown(&self) -> Result<(), RuntimeError> {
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
