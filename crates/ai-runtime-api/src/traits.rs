//! The runtime traits (plan §4.2, §4.3, §4.5). Only an adapter crate implements them.

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::{
    CompileOutcome, DeviceDescriptor, DeviceId, InferenceRequest, InferenceResponse, InferenceStream, InferenceTask, JobId, ModelId, ModelManifest,
    ModelStatus, ProviderProbe, ResourceEstimate, RuntimeConfig, RuntimeError, RuntimeHealth, RuntimeMetrics,
};

/// The model registry. `register_local` may only reference a file that already
/// exists; no implementation may download (plan §4.2 policy).
#[async_trait]
pub trait ModelRegistry: Send + Sync {
    async fn register_local(&self, manifest: ModelManifest) -> Result<ModelId, RuntimeError>;
    async fn inspect(&self, model_id: &ModelId) -> Result<ModelStatus, RuntimeError>;
    async fn assess(&self, model_id: &ModelId, device: Option<DeviceId>) -> Result<ResourceEstimate, RuntimeError>;
    async fn list(&self) -> Result<Vec<ModelStatus>, RuntimeError>;
    async fn unregister(&self, model_id: &ModelId) -> Result<(), RuntimeError>;
}

#[async_trait]
pub trait InferenceRuntime: Send + Sync {
    async fn start(&self, config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError>;
    async fn health(&self) -> Result<RuntimeHealth, RuntimeError>;
    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError>;
    async fn load_model(&self, model_id: &ModelId, device: Option<DeviceId>, cancel: CancellationToken) -> Result<ModelStatus, RuntimeError>;
    async fn unload_model(&self, model_id: &ModelId) -> Result<(), RuntimeError>;
    async fn submit(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError>;
    async fn submit_stream(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceStream, RuntimeError>;
    async fn cancel_job(&self, job_id: &JobId) -> Result<(), RuntimeError>;
    async fn shutdown(&self) -> Result<(), RuntimeError>;

    /// Compiles a loaded or registered model for a device ahead of its first run
    /// (CFA4-MODEL-RUNTIME-MANAGER-001 MR-15). A runtime with no separate compile step keeps the
    /// default, which says so instead of pretending to have compiled.
    async fn compile_model(&self, model_id: &ModelId, device: Option<DeviceId>, cancel: CancellationToken) -> Result<CompileOutcome, RuntimeError> {
        let _ = (model_id, device, cancel);
        Err(RuntimeError::AdapterIncompatible("this runtime has no model compile step".into()))
    }

    /// Counters and gauges of this runtime (CFA4-MODEL-RUNTIME-MANAGER-001 MR-03).
    ///
    /// `None` is unknown, never zero: an adapter that cannot measure a value returns nothing and
    /// does not guess. The default answer is "everything unknown", so an adapter that does not
    /// measure keeps working without a change. The call is read-only: it never chooses or changes
    /// a device (that is `cfa4-route`, MRM 1.2 AC-14).
    async fn metrics(&self) -> Result<RuntimeMetrics, RuntimeError> {
        Ok(RuntimeMetrics::default())
    }
}

#[async_trait]
pub trait RuntimeProviderFactory: Send + Sync {
    fn provider_id(&self) -> &'static str;
    fn supported_tasks(&self) -> Vec<InferenceTask>;
    async fn probe(&self) -> Result<ProviderProbe, RuntimeError>;
    async fn create(&self, config: RuntimeConfig) -> Result<Box<dyn InferenceRuntime>, RuntimeError>;
}
