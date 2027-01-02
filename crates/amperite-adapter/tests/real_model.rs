//! The runtime against the real, locally built service and a real model (SZ4c smoke). Skipped
//! unless `CFA4_AMPERITE_BIN`, `CFA4_AMPERITE_GPU` and `CFA4_AMPERITE_VERSION` are set and there
//! is a model: `CFA4_AMPERITE_MODEL`, or a pack in `CFA4_MODELS_DIR` (default
//! `/opt/AI-modells/CFA4`) (D15: CFA4 ships neither).
//!
//! `real_model_gates` is the F6 part that goes through the adapter, for any model (plan §12, D21);
//! `scripts/amperite/f6-gates.sh` runs it with the other gates.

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

/// `CFA4_AMPERITE_MODEL`, else the first pack in `CFA4_MODELS_DIR` or [`TEST_MODELS_DIR`] (part 1
/// of a multi-part one).
fn test_model() -> Option<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("CFA4_AMPERITE_MODEL") {
        return Some(path.into());
    }
    let later_part = |stem: &str| stem.rsplit_once('-').is_some_and(|(_, n)| n.len() == 2 && n != "01" && n.bytes().all(|b| b.is_ascii_digit()));
    let dir = std::env::var_os("CFA4_MODELS_DIR").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| TEST_MODELS_DIR.into());
    std::fs::read_dir(dir)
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

const LONG: Duration = Duration::from_secs(900);

/// The runtime over the real service and model, and its configuration; `None` when not set up.
fn real_runtime(test: &str) -> Option<(AmperiteRuntime, RuntimeConfig, PathBuf)> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(bin), Some(model), Some(gpu), Some(version)) = (var("CFA4_AMPERITE_BIN"), test_model(), var("CFA4_AMPERITE_GPU"), var("CFA4_AMPERITE_VERSION"))
    else {
        println!("skipped: the CFA4_AMPERITE_* variables are not set or there is no model");
        return None;
    };
    let data_dir = std::env::temp_dir().join(format!("cfa4-amperite-{test}-{}", std::process::id()));
    let config = AmperiteConfig {
        executable: bin.into(),
        allowed_versions: vec![version],
        model: PathBuf::new(),
        data_dir: data_dir.clone(),
        gpu_ids: vec![gpu],
        startup_timeout: LONG,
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
        startup_timeout: LONG,
        shutdown_timeout: Duration::from_secs(60),
    };
    Some((runtime, runtime_config, data_dir))
}

#[test]
fn real_service_smoke() {
    let Some((runtime, runtime_config, data_dir)) = real_runtime("real") else { return };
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

/// Memory in use on the card with this UUID (MiB), if `nvidia-smi` can tell.
fn vram_used_mib(gpu: &str) -> Option<u64> {
    let out = std::process::Command::new("nvidia-smi").args(["--query-gpu=memory.used", "--format=csv,noheader,nounits", "-i", gpu]).output().ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

async fn answer(runtime: &AmperiteRuntime, job: &str, prompt: &str) -> Result<String, String> {
    let mut r = request(job, prompt, 64);
    r.options.seed = Some(1);
    match runtime.submit(r, CancellationToken::new()).await {
        Ok(InferenceResponse { output: InferenceOutput::Text { content }, .. }) if !content.is_empty() => Ok(content),
        Ok(other) => Err(format!("no text: {:?}", other.finish_reason)),
        Err(e) => Err(e.to_string()),
    }
}

/// F6 gates that go through the adapter: determinism, long prompt and scratch allocation, repeated
/// unload and reload. Every gate prints one `GATE <name> PASS|FAIL|NOT_RUN` line.
#[test]
fn real_model_gates() {
    let Some((runtime, runtime_config, data_dir)) = real_runtime("gates") else { return };
    let gpu = std::env::var("CFA4_AMPERITE_GPU").unwrap_or_default();
    let words: usize = std::env::var("CFA4_AMPERITE_LONG_WORDS").ok().and_then(|v| v.parse().ok()).unwrap_or(6000).min(1_000_000);
    let mut failed = Vec::new();
    let mut gate = |name: &str, result: Result<String, String>| match result {
        Ok(note) => println!("GATE {name} PASS {note}"),
        Err(why) => {
            println!("GATE {name} FAIL {why}");
            failed.push(name.to_string());
        }
    };
    let tokio = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    tokio.block_on(async {
        let id: ModelId = "m".into();
        let no = CancellationToken::new;
        runtime.start(runtime_config).await.unwrap();
        runtime.load_model(&id, None, no()).await.unwrap();
        let loaded = vram_used_mib(&gpu);

        let question = "List the first eight prime numbers, then explain why 9 is not one.";
        let first = answer(&runtime, "d0", question).await;
        let mut same = first.clone().map(|_| "3 runs".to_string());
        for job in ["d1", "d2"] {
            if same.is_ok() && answer(&runtime, job, question).await != first {
                same = Err(format!("run {job} differs"));
            }
        }
        gate("determinism", same);

        let long = format!("{}\nIn one word: which animal is mentioned above?", "The quick brown fox jumps over the lazy dog. ".repeat(words / 9 + 1));
        let long = answer(&runtime, "long", &long).await;
        let after = answer(&runtime, "after-long", question).await;
        gate(
            "long_prompt_scratch",
            long.and(after)
                .and_then(|a| if Ok(&a) == first.as_ref() { Ok(format!("{words} words")) } else { Err("the short answer changed afterwards".into()) }),
        );

        let mut cycles = Ok(());
        let mut last = loaded;
        for cycle in 0..3 {
            if let Err(e) = runtime.unload_model(&id).await {
                cycles = Err(e.to_string());
                break;
            }
            if let Err(e) = runtime.load_model(&id, None, no()).await {
                cycles = Err(e.to_string());
                break;
            }
            last = vram_used_mib(&gpu);
            if answer(&runtime, &format!("r{cycle}"), question).await != first {
                cycles = Err(format!("answer differs after reload {cycle}"));
                break;
            }
        }
        gate("reload", cycles.map(|()| "3 cycles".into()));
        match (loaded, last) {
            // 256 MiB of slack for the driver and other users of the card.
            (Some(a), Some(b)) if b <= a.saturating_add(256) => gate("vram_growth", Ok(format!("{a} -> {b} MiB"))),
            (Some(a), Some(b)) => gate("vram_growth", Err(format!("{a} -> {b} MiB"))),
            _ => println!("GATE vram_growth NOT_RUN nvidia-smi gave no value"),
        }
        runtime.shutdown().await.unwrap();
    });
    let _ = std::fs::remove_dir_all(data_dir);
    assert!(failed.is_empty(), "failed gates: {failed:?}");
}
