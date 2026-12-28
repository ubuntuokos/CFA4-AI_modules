//! A scripted in-memory runtime for adapter contract tests. Not a product component.

use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::*;

/// What the mock does to a streamed request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamScript {
    /// Two text chunks, then a `Final` event.
    Complete,
    /// Two text chunks, then the channel closes: must be treated as failure.
    SilentEnd,
    /// One chunk, then an error item.
    Fail,
}

#[derive(Debug)]
pub struct MockRuntime {
    pub script: StreamScript,
    state: Mutex<RuntimeState>,
}

impl MockRuntime {
    pub fn new(script: StreamScript) -> Self {
        Self { script, state: Mutex::new(RuntimeState::Disabled) }
    }

    fn version() -> RuntimeVersion {
        RuntimeVersion { cfa4_adapter_version: "mock".into(), upstream_magnitude_revision: "none".into(), engine_abi: None, build_profile: "test".into() }
    }

    fn set(&self, next: RuntimeState) -> Result<RuntimeState, RuntimeError> {
        let mut g = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let new = g.transition(next)?;
        *g = new.clone();
        Ok(new)
    }

    fn current(&self) -> RuntimeState {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn health_now(&self) -> RuntimeHealth {
        RuntimeHealth {
            state: self.current(),
            version: Self::version(),
            active_jobs: 0,
            resident_models: 0,
            available_devices: vec![cpu_device()],
            warnings: Vec::new(),
        }
    }
}

fn cpu_device() -> DeviceDescriptor {
    DeviceDescriptor {
        id: "cpu0".into(),
        backend: BackendKind::Cpu,
        name: "mock cpu".into(),
        vendor: None,
        total_memory_bytes: None,
        available_memory_bytes: None,
        is_available: true,
        capability_tags: Vec::new(),
    }
}

#[async_trait]
impl InferenceRuntime for MockRuntime {
    async fn start(&self, config: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
        config.validate()?;
        if !config.enabled {
            return Err(RuntimeError::RuntimeUnavailable);
        }
        self.set(RuntimeState::Starting)?;
        self.set(RuntimeState::Ready)?;
        Ok(self.health_now())
    }

    async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
        Ok(self.health_now())
    }

    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
        Ok(vec![cpu_device()])
    }

    async fn load_model(&self, model_id: &ModelId, _device: Option<DeviceId>, cancel: CancellationToken) -> Result<ModelStatus, RuntimeError> {
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        Err(RuntimeError::ModelIncompatible(format!("mock has no model {model_id}")))
    }

    async fn unload_model(&self, _model_id: &ModelId) -> Result<(), RuntimeError> {
        Ok(())
    }

    async fn submit(&self, request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let device_requested = Some(request.device_preference.clone());
        Ok(InferenceResponse {
            job_id: request.job_id,
            output: InferenceOutput::Text { content: "ok".into() },
            finish_reason: FinishReason::Completed,
            usage: None,
            device_used: Some("cpu0".into()),
            device_requested,
            warnings: Vec::new(),
        })
    }

    async fn submit_stream(&self, _request: InferenceRequest, cancel: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        if cancel.is_cancelled() {
            return Err(RuntimeError::Cancelled);
        }
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let script = self.script;
        tokio::spawn(async move {
            let _ = tx.send(Ok(InferenceChunk::Text { delta: "he".into() })).await;
            match script {
                StreamScript::Fail => {
                    let _ = tx.send(Err(RuntimeError::EngineCrashed("scripted".into()))).await;
                }
                StreamScript::SilentEnd => {
                    let _ = tx.send(Ok(InferenceChunk::Text { delta: "llo".into() })).await;
                }
                StreamScript::Complete => {
                    let _ = tx.send(Ok(InferenceChunk::Text { delta: "llo".into() })).await;
                    let _ = tx
                        .send(Ok(InferenceChunk::Final {
                            finish_reason: FinishReason::Completed,
                            usage: None,
                            device_used: Some("cpu0".into()),
                            warnings: Vec::new(),
                        }))
                        .await;
                }
            }
        });
        Ok(rx)
    }

    async fn cancel_job(&self, _job_id: &JobId) -> Result<(), RuntimeError> {
        Ok(())
    }

    async fn shutdown(&self) -> Result<(), RuntimeError> {
        self.set(RuntimeState::Stopping)?;
        self.set(RuntimeState::Stopped)?;
        Ok(())
    }

    /// The mock measures nothing: every value stays unknown, `restarts` is a real zero.
    async fn metrics(&self) -> Result<RuntimeMetrics, RuntimeError> {
        Ok(RuntimeMetrics::default())
    }
}

#[derive(Debug, Default)]
pub struct MockFactory;

#[async_trait]
impl RuntimeProviderFactory for MockFactory {
    fn provider_id(&self) -> &'static str {
        "mock"
    }
    fn supported_tasks(&self) -> Vec<InferenceTask> {
        vec![InferenceTask::TextGeneration]
    }
    async fn probe(&self) -> Result<ProviderProbe, RuntimeError> {
        Ok(ProviderProbe {
            available: true,
            version: Some(MockRuntime::version()),
            backends: vec![BackendKind::Cpu],
            devices: vec![cpu_device()],
            incompatibilities: Vec::new(),
        })
    }
    async fn create(&self, config: RuntimeConfig) -> Result<Box<dyn InferenceRuntime>, RuntimeError> {
        config.validate()?;
        Ok(Box::new(MockRuntime::new(StreamScript::Complete)))
    }
}
