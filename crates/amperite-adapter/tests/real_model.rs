//! The runtime against the real, locally built service and a real model (SZ4c smoke). Skipped
//! unless `CFA4_AMPERITE_BIN`, `CFA4_AMPERITE_GPU` and `CFA4_AMPERITE_VERSION` are set and there
//! is a model: `CFA4_AMPERITE_MODEL` or a pack in `/opt/AI-modells/CFA4` (D15: CFA4 ships neither).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use cfa4_ai_runtime_api::*;
use cfa4_amperite_adapter::{AmperiteConfig, AmperiteRuntime};
use tokio_util::sync::CancellationToken;

/// Where test models live on the owner's machine (owner decision, 2027-01-02): nothing is
/// downloaded or kept anywhere else.
const TEST_MODELS_DIR: &str = "/opt/AI-modells/CFA4";

/// `CFA4_AMPERITE_MODEL`, else the first pack in [`TEST_MODELS_DIR`] (part 1 of a multi-part one).
fn test_model() -> Option<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("CFA4_AMPERITE_MODEL") {
        return Some(path.into());
    }
    let later_part = |stem: &str| stem.rsplit_once('-').is_some_and(|(_, n)| n.len() == 2 && n != "01" && n.bytes().all(|b| b.is_ascii_digit()));
    std::fs::read_dir(TEST_MODELS_DIR)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "basalt") && p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| !later_part(s)))
        .min()
}

struct Registry(PathBuf);

#[async_trait]
impl ModelRegistry for Registry {
    async fn register_local(&self, m: ModelManifest) -> Result<ModelId, RuntimeError> {
        Ok(m.id)
    }
    async fn inspect(&self, id: &ModelId) -> Result<ModelStatus, RuntimeError> {
        let manifest = ModelManifest {
            id: id.clone(),
            display_name: id.clone(),
            local_path: self.0.clone(),
            format: "basalt".into(),
            file_size_bytes: std::fs::metadata(&self.0).map_or(0, |m| m.len()),
            sha256: None,
            source_uri: None,
            model_license: None,
            accepted_license: true,
            user_installed: true,
            runtime_compatibility: Vec::new(),
            task_capabilities: Vec::new(),
        };
        Ok(ModelStatus { manifest, state: ModelState::Ready, estimate: None, resident_devices: Vec::new(), last_error: None })
    }
    async fn assess(&self, _: &ModelId, _: Option<DeviceId>) -> Result<ResourceEstimate, RuntimeError> {
        Err(RuntimeError::RuntimeUnavailable)
    }
    async fn list(&self) -> Result<Vec<ModelStatus>, RuntimeError> {
        Ok(Vec::new())
    }
    async fn unregister(&self, _: &ModelId) -> Result<(), RuntimeError> {
        Ok(())
    }
}

fn request(job: &str, prompt: &str, max: u32) -> InferenceRequest {
    InferenceRequest {
        job_id: job.into(),
        model_id: "m".into(),
        task: InferenceTask::ChatCompletion,
        input: InferenceInput::Text { prompt: prompt.into() },
        options: InferenceOptions {
            max_output_tokens: Some(max),
            temperature: Some(0.0),
            top_p: None,
            seed: None,
            stop_sequences: Vec::new(),
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Interactive,
        deadline_ms: None,
        trace_id: "smoke".into(),
    }
}

#[test]
fn real_service_smoke() {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(bin), Some(model), Some(gpu), Some(version)) = (var("CFA4_AMPERITE_BIN"), test_model(), var("CFA4_AMPERITE_GPU"), var("CFA4_AMPERITE_VERSION"))
    else {
        println!("skipped: the CFA4_AMPERITE_* variables are not set or there is no model");
        return;
    };
    let data_dir = std::env::temp_dir().join(format!("cfa4-amperite-real-{}", std::process::id()));
    let long = Duration::from_secs(900);
    let config = AmperiteConfig {
        executable: bin.into(),
        allowed_versions: vec![version],
        model: PathBuf::new(),
        data_dir: data_dir.clone(),
        gpu_ids: vec![gpu],
        startup_timeout: long,
        shutdown_timeout: Duration::from_secs(60),
    };
    let runtime = AmperiteRuntime::new(config, "real".into(), Arc::new(Registry(model)));
    let runtime_config = RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cuda],
        default_device: None,
        max_parallel_jobs: 1,
        max_resident_models: 1,
        memory_reserve_percent: 10,
        allow_cpu_fallback: false,
        local_only: true,
        startup_timeout: long,
        shutdown_timeout: Duration::from_secs(60),
    };
    let tokio = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    tokio.block_on(async {
        let id: ModelId = "m".into();
        let no = CancellationToken::new;
        let begun = Instant::now();
        runtime.start(runtime_config).await.unwrap();
        runtime.load_model(&id, None, no()).await.unwrap();
        println!("loaded in {:?}", begun.elapsed());

        let reply = runtime.submit(request("a", "Name three colours.", 32), no()).await.unwrap();
        println!("submit: {:?} {:?} {:?}", reply.output, reply.finish_reason, reply.usage);
        assert!(matches!(&reply.output, InferenceOutput::Text { content } if !content.is_empty()));

        let stream = runtime.submit_stream(request("b", "Count from 1 to 10.", 64), no()).await.unwrap();
        let all = collect_stream("b".into(), stream, 1 << 16).await.unwrap();
        println!("stream: {:?} {:?} {:?}", all.output, all.finish_reason, all.usage);
        assert!(matches!(&all.output, InferenceOutput::Text { content } if !content.is_empty()));

        let stream = runtime.submit_stream(request("c", "Write a very long story.", 2000), no()).await.unwrap();
        tokio::time::sleep(Duration::from_secs(3)).await;
        runtime.cancel_job(&"c".into()).await.unwrap();
        let cancelled = collect_stream("c".into(), stream, 1 << 20).await;
        println!("cancel: {cancelled:?}");
        assert!(matches!(cancelled, Err(RuntimeError::Cancelled)));
        assert!(runtime.submit(request("d", "Say ok.", 16), no()).await.is_ok());

        runtime.unload_model(&id).await.unwrap();
        assert_eq!(runtime.health().await.unwrap().resident_models, 0);
        let begun = Instant::now();
        runtime.load_model(&id, None, no()).await.unwrap();
        println!("reloaded in {:?}", begun.elapsed());
        runtime.shutdown().await.unwrap();
    });
    let _ = std::fs::remove_dir_all(data_dir);
}
