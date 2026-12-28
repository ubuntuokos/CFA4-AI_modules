//! The local language model behind the service (CFA4-DEV-OPENSET-LLM-002, H6): the llama.cpp provider,
//! addressed like every other runtime by the model's registry id.
//!
//! The provider loads a folder that holds exactly one `.gguf`, while the user's download folder may hold
//! several. So each load gets a private folder, named by the weight hash, with one link to the registered
//! file. The worker resolves the link, so its sandbox rule names the file that is really read.

use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf, sync::Arc, time::Duration};

use async_trait::async_trait;
use cfa4_ai_model_registry::LocalModelRegistry;
use cfa4_ai_runtime_api::*;
use tokio_util::sync::CancellationToken;

/// A runtime that takes registry ids and hands the provider the folder it needs.
pub struct RegistryRuntime {
    inner: Box<dyn InferenceRuntime>,
    registry: Arc<LocalModelRegistry>,
    links: PathBuf,
    /// The registry id of the loaded model and the folder the provider knows it by.
    loaded: tokio::sync::Mutex<Option<(ModelId, String)>>,
}

impl RegistryRuntime {
    /// What the service starts the provider with: one local job on the processor or a named card.
    #[must_use]
    pub fn start_config() -> RuntimeConfig {
        RuntimeConfig {
            enabled: true,
            allowed_backends: vec![BackendKind::Cpu],
            default_device: None,
            max_parallel_jobs: 1,
            max_resident_models: 1,
            memory_reserve_percent: 10,
            allow_cpu_fallback: false,
            local_only: true,
            startup_timeout: Duration::from_secs(60),
            shutdown_timeout: Duration::from_secs(5),
        }
    }

    /// `links` is a private directory of the service; it is created when the first model is loaded.
    pub fn new(inner: Box<dyn InferenceRuntime>, registry: Arc<LocalModelRegistry>, links: PathBuf) -> Self {
        Self { inner, registry, links, loaded: tokio::sync::Mutex::new(None) }
    }

    fn folder_for(&self, manifest: &ModelManifest) -> Result<String, RuntimeError> {
        if !manifest.format.eq_ignore_ascii_case("gguf") {
            return Err(RuntimeError::ModelIncompatible(format!("the local language model needs a GGUF file, not `{}`", manifest.format)));
        }
        let hash = manifest
            .sha256
            .as_deref()
            .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| RuntimeError::ModelIntegrity("the model has no SHA-256".into()))?;
        let io = |e: std::io::Error| RuntimeError::Internal(format!("cannot prepare the model folder: {e}"));
        let file = fs::canonicalize(&manifest.local_path).map_err(|e| RuntimeError::ModelIntegrity(format!("{}: {e}", manifest.local_path.display())))?;
        let dir = self.links.join(hash);
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(io)?;
        let link = dir.join("model.gguf");
        match fs::remove_file(&link) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
            _ => {}
        }
        std::os::unix::fs::symlink(file, &link).map_err(io)?;
        dir.to_str().map(str::to_owned).ok_or_else(|| RuntimeError::Internal("the model folder path is not UTF-8".into()))
    }
}

#[async_trait]
impl InferenceRuntime for RegistryRuntime {
    async fn start(&self, config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
        self.inner.start(config).await
    }

    async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
        self.inner.health().await
    }

    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
        self.inner.enumerate_devices().await
    }

    async fn load_model(&self, model_id: &ModelId, device: Option<DeviceId>, cancel: CancellationToken) -> Result<ModelStatus, RuntimeError> {
        // Re-hashes the file, so a changed download is caught before the engine reads it.
        let status = self.registry.inspect(model_id).await?;
        match status.state {
            ModelState::Ready => {}
            ModelState::LicensePending => return Err(RuntimeError::LicenseRequired(format!("accept the licence of `{model_id}` first"))),
            other => return Err(RuntimeError::ModelIntegrity(format!("`{model_id}` cannot be loaded: {other:?}"))),
        }
        let folder = self.folder_for(&status.manifest)?;
        let mut loaded = self.loaded.lock().await;
        if !matches!(self.inner.health().await, Ok(h) if h.state == RuntimeState::Ready) {
            self.inner.start(Self::start_config()).await?;
        }
        let mut out = self.inner.load_model(&folder, device, cancel).await?;
        out.manifest = status.manifest;
        *loaded = Some((model_id.clone(), folder));
        Ok(out)
    }

    async fn unload_model(&self, model_id: &ModelId) -> Result<(), RuntimeError> {
        let mut loaded = self.loaded.lock().await;
        let Some((id, folder)) = loaded.as_ref() else {
            return Err(RuntimeError::InvalidRequest("no model is loaded".into()));
        };
        if id != model_id {
            return Err(RuntimeError::InvalidRequest("another model is loaded".into()));
        }
        self.inner.unload_model(folder).await?;
        *loaded = None;
        Ok(())
    }

    async fn submit(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        check_model(&*self.loaded.lock().await, &request)?;
        self.inner.submit(request, cancel).await
    }

    async fn submit_stream(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        check_model(&*self.loaded.lock().await, &request)?;
        self.inner.submit_stream(request, cancel).await
    }

    async fn cancel_job(&self, job_id: &JobId) -> Result<(), RuntimeError> {
        self.inner.cancel_job(job_id).await
    }

    async fn shutdown(&self) -> Result<(), RuntimeError> {
        *self.loaded.lock().await = None;
        self.inner.shutdown().await
    }

    async fn metrics(&self) -> Result<RuntimeMetrics, RuntimeError> {
        self.inner.metrics().await
    }
}

/// A request for another model must not be answered by the loaded one.
fn check_model(loaded: &Option<(ModelId, String)>, request: &InferenceRequest) -> Result<(), RuntimeError> {
    match loaded {
        Some((id, _)) if *id != request.model_id => Err(RuntimeError::InvalidRequest(format!("`{}` is not the loaded model", request.model_id))),
        _ => Ok(()),
    }
}
