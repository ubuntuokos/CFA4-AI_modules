//! The registry-id adapter of the local language model, over a fake provider that records what it gets.

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use cfa4_ai_model_registry::LocalModelRegistry;
use cfa4_ai_runtime_api::{
    mock::{MockRuntime, StreamScript},
    *,
};
use cfa4_ai_service::local::RegistryRuntime;
use tokio_util::sync::CancellationToken;

struct Fake {
    mock: MockRuntime,
    folders: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl InferenceRuntime for Fake {
    async fn start(&self, c: RuntimeConfig) -> Result<RuntimeHealth, RuntimeError> {
        self.mock.start(c).await
    }
    async fn health(&self) -> Result<RuntimeHealth, RuntimeError> {
        self.mock.health().await
    }
    async fn enumerate_devices(&self) -> Result<Vec<DeviceDescriptor>, RuntimeError> {
        self.mock.enumerate_devices().await
    }
    async fn load_model(&self, id: &ModelId, _: Option<DeviceId>, _: CancellationToken) -> Result<ModelStatus, RuntimeError> {
        // the provider's rule: a folder with exactly one model in it
        let files: Vec<_> = std::fs::read_dir(id).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(files.len(), 1, "{files:?}");
        assert_eq!(std::fs::read(&files[0]).unwrap(), b"weights");
        self.folders.lock().unwrap().push(id.clone());
        let manifest = manifest(id, Path::new(id));
        Ok(ModelStatus { manifest, state: ModelState::Resident, estimate: None, resident_devices: vec!["cpu0".into()], last_error: None })
    }
    async fn unload_model(&self, id: &ModelId) -> Result<(), RuntimeError> {
        assert_eq!(Some(id), self.folders.lock().unwrap().last(), "the provider knows the model by its folder");
        Ok(())
    }
    async fn submit(&self, r: InferenceRequest, c: CancellationToken) -> Result<InferenceResponse, RuntimeError> {
        self.mock.submit(r, c).await
    }
    async fn submit_stream(&self, r: InferenceRequest, c: CancellationToken) -> Result<InferenceStream, RuntimeError> {
        self.mock.submit_stream(r, c).await
    }
    async fn cancel_job(&self, id: &JobId) -> Result<(), RuntimeError> {
        self.mock.cancel_job(id).await
    }
    async fn shutdown(&self) -> Result<(), RuntimeError> {
        self.mock.shutdown().await
    }
}

fn manifest(id: &str, path: &Path) -> ModelManifest {
    ModelManifest {
        id: id.into(),
        display_name: id.into(),
        local_path: path.to_path_buf(),
        format: "gguf".into(),
        file_size_bytes: 7,
        sha256: None,
        source_uri: None,
        model_license: Some("Apache-2.0".into()),
        accepted_license: false,
        user_installed: true,
        runtime_compatibility: Vec::new(),
        task_capabilities: vec!["text_generation".into()],
    }
}

fn request(model: &str) -> InferenceRequest {
    InferenceRequest {
        job_id: "job".into(),
        model_id: model.into(),
        task: InferenceTask::TextGeneration,
        input: InferenceInput::Text { prompt: "szia".into() },
        options: InferenceOptions {
            max_output_tokens: None,
            temperature: None,
            top_p: None,
            seed: None,
            stop_sequences: Vec::new(),
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Interactive,
        deadline_ms: None,
        trace_id: "t".into(),
    }
}

#[tokio::test]
async fn a_registry_id_loads_only_an_accepted_model_from_its_own_folder() {
    let dir = tempfile::tempdir().unwrap();
    // two models side by side, as in a download folder
    let file = dir.path().join("a.gguf");
    std::fs::write(&file, b"weights").unwrap();
    std::fs::write(dir.path().join("b.gguf"), b"other").unwrap();
    let registry = Arc::new(LocalModelRegistry::new());
    registry.register_local(manifest("a", &file)).await.unwrap();
    let folders = Arc::new(Mutex::new(Vec::new()));
    let inner = Fake { mock: MockRuntime::new(StreamScript::Complete), folders: folders.clone() };
    let runtime = RegistryRuntime::new(Box::new(inner), registry.clone(), dir.path().join("links"));
    let id = "a".to_owned();

    let refused = runtime.load_model(&id, None, CancellationToken::new()).await;
    assert!(matches!(refused, Err(RuntimeError::LicenseRequired(_))), "{refused:?}");
    assert!(folders.lock().unwrap().is_empty());

    registry.accept_license("a").unwrap();
    for _ in 0..2 {
        let status = runtime.load_model(&id, None, CancellationToken::new()).await.unwrap();
        assert_eq!(status.manifest.id, "a");
    }
    runtime.submit(request("a"), CancellationToken::new()).await.unwrap();
    assert!(runtime.submit(request("b"), CancellationToken::new()).await.is_err());
    assert!(runtime.unload_model(&"b".to_owned()).await.is_err());
    runtime.unload_model(&id).await.unwrap();

    // a file that changed after registration is not loaded
    std::fs::write(&file, b"WEIGHTS").unwrap();
    assert!(matches!(runtime.load_model(&id, None, CancellationToken::new()).await, Err(RuntimeError::ModelIntegrity(_))));
}
