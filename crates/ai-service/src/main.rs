//! `cfa4-ai-service --data-dir <dir> [--provider llm-llamacpp|magnitude|amperite] [--port N] [--onnx-worker <file>] [--recon-worker <file>]`
//! llm-llamacpp: `[--llm-worker <file>] [--llama-server <file>]`, default the files of the `cfa4-llm` package.
//! magnitude: `--installation <installation.json> --revision <git>`; the default provider when
//! `--installation` is given.
//! amperite: `--amperite <basalt> --amperite-version <line>`, the user's local build; only with an
//! NVIDIA `sm_86` card.
//! `--allowed-gpus <PCI addresses>` and `--vulkan-devices <indices>` limit the GPUs (comma separated,
//! empty for none); the editor reserves their memory first (CFA4-VRAMSHARE-001 26).
//! Token: environment `CFA4_AI_SERVICE_TOKEN` (at least 32 characters), never argv. Exits when
//! stdin closes (the editor that started it is gone).

use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use cfa4_ai_model_registry::LocalModelRegistry;
use cfa4_ai_runtime_api::{DeviceProfile, InferenceRuntime, RuntimeProviderFactory};
use cfa4_ai_service::engine_files;
use cfa4_ai_service::{
    api::{Service, ready_line},
    gpus,
    hardware::system_provider,
    local::RegistryRuntime,
    onnx_jobs::{ONNX_WORKER, OnnxJobs},
    recon_jobs::{RECON_WORKER, ReconJobs},
    server::{self, Handler},
};
use cfa4_amperite_adapter::{AmperiteConfig, AmperiteFactory};
use cfa4_llm_worker::provider::{LlamaCppConfig, LlamaCppRuntime};
#[cfg(feature = "magnitude")]
use cfa4_magnitude_adapter::{GpuAllowance, MagnitudeInstall, MagnitudeRuntime};
use cfa4_tasks::gpumem::PciAddress;

/// Where the `cfa4-llm` package puts its worker and engine.
const LLM_WORKER: &str = "/usr/lib/cfa4/ai/cfa4-llm-worker";
const LLAMA_SERVER: &str = "/usr/lib/cfa4/llm-engine/llama-server";
/// Where the optional `cfa4-llm-vulkan` package puts its engine (the worker looks at the same place).
const VULKAN_ENGINE: &str = "/usr/lib/cfa4/llm-engine-vulkan/llama-server";
/// Context of the local language model in tokens: a 16 000 token request of the local API and its
/// answer fit (CFA4-DEV-OPENSET-LLM-002 13A.8; measured +532 MB of peak memory over 8192).
const LLM_CONTEXT: u32 = 20_480;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn llama(args: &[String], data_dir: &Path, registry: Arc<LocalModelRegistry>) -> Result<RegistryRuntime, String> {
    let file = |name: &str, default: &str| PathBuf::from(arg(args, name).unwrap_or_else(|| default.to_owned()));
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let mut config = LlamaCppConfig::new(file("--llm-worker", LLM_WORKER), file("--llama-server", LLAMA_SERVER), runtime_dir);
    config.context = LLM_CONTEXT;
    let config = config.with_gpu_engine(Some(PathBuf::from(VULKAN_ENGINE)).filter(|p| p.is_file()));
    config.validate().map_err(|e| format!("the local language model is not installed: {e}"))?;
    let inner = LlamaCppRuntime::new(config, RegistryRuntime::start_config());
    Ok(RegistryRuntime::new(Box::new(inner), registry, data_dir.join("llm-models")))
}

/// The Amperite factory for the cards the editor allows; an error when there is no `sm_86` card
/// (D17: nothing offers the provider then, and it is never replaced by another one).
fn amperite(
    args: &[String],
    data_dir: &Path,
    registry: Arc<LocalModelRegistry>,
    devices: &[DeviceProfile],
    allowed: Option<&[PciAddress]>,
) -> Result<(AmperiteFactory, PathBuf), String> {
    let need = |name: &str| arg(args, name).ok_or_else(|| format!("{name} is required"));
    let executable = PathBuf::from(need("--amperite")?);
    let config = AmperiteConfig {
        executable: executable.clone(),
        allowed_versions: vec![need("--amperite-version")?],
        model: PathBuf::new(),
        data_dir: std::path::absolute(data_dir.join("amperite")).map_err(|e| e.to_string())?,
        gpu_ids: Vec::new(),
        // a large model takes long to load; the load can be cancelled
        startup_timeout: Duration::from_secs(1800),
        shutdown_timeout: Duration::from_secs(60),
    };
    let cards: Vec<DeviceProfile> = devices.iter().filter(|d| allowed.is_none_or(|a| gpus::listed(d, a))).cloned().collect();
    let factory = AmperiteFactory::new(config, registry, &cards).ok_or("no usable NVIDIA sm_86 card: the amperite provider is not offered")?;
    Ok((factory, executable))
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let token = std::env::var("CFA4_AI_SERVICE_TOKEN").map_err(|_| "CFA4_AI_SERVICE_TOKEN is not set")?;
    if token.len() < 32 {
        return Err("CFA4_AI_SERVICE_TOKEN must be at least 32 characters".into());
    }
    let data_dir = PathBuf::from(arg(&args, "--data-dir").ok_or("--data-dir is required")?);
    let port: u16 = arg(&args, "--port").map_or(Ok(0), |p| p.parse().map_err(|_| "bad --port"))?;
    // The cards the editor reserved (CFA4-VRAMSHARE-001 26.4); without the switch nothing is limited.
    let allowed = arg(&args, "--allowed-gpus").map(|t| gpus::parse_pci_list(&t)).transpose()?;
    let vulkan = gpus::parse_index_list(&arg(&args, "--vulkan-devices").unwrap_or_default())?;
    #[cfg(not(feature = "magnitude"))]
    let _ = vulkan;
    let registry = Arc::new(LocalModelRegistry::new());
    let job_locks = data_dir.join("job-locks");
    let tokio_rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())?;
    let hardware = system_provider();
    let default = if arg(&args, "--installation").is_some() { "magnitude" } else { "llm-llamacpp" };
    let runtime: Arc<dyn InferenceRuntime> = match arg(&args, "--provider").as_deref().unwrap_or(default) {
        #[cfg(feature = "magnitude")]
        "magnitude" => {
            let install = MagnitudeInstall {
                installation: PathBuf::from(arg(&args, "--installation").ok_or("--installation is required")?),
                data_dir,
                upstream_revision: arg(&args, "--revision").ok_or("--revision is required")?,
            };
            let mut magnitude = MagnitudeRuntime::new(install).with_registry(registry.clone());
            if let Some(allowed) = &allowed {
                // A failed probe leaves the CUDA list empty: less, never every card.
                let devices = tokio_rt.block_on(hardware.probe()).map(|p| p.devices).unwrap_or_default();
                magnitude = magnitude.with_gpus(GpuAllowance { cuda_uuids: gpus::uuids(&devices, allowed), vulkan_devices: vulkan.clone() });
            }
            Arc::new(magnitude)
        }
        // No silent fallback (plan 10.1): a build without Magnitude refuses it, it does not pick another provider.
        #[cfg(not(feature = "magnitude"))]
        "magnitude" => return Err("this build has no Magnitude provider (built without the `magnitude` feature)".into()),
        "llm-llamacpp" => Arc::new(llama(&args, &data_dir, registry.clone())?),
        "amperite" => {
            // A failed probe finds no card: less, never a guess.
            let devices = tokio_rt.block_on(hardware.probe()).map(|p| p.devices).unwrap_or_default();
            let (factory, executable) = amperite(&args, &data_dir, registry.clone(), &devices, allowed.as_deref())?;
            let runtime = tokio_rt.block_on(factory.create(RegistryRuntime::start_config())).map_err(|e| e.to_string())?;
            tokio_rt.spawn(cfa4_ai_service::database::record_amperite_at_start(hardware.clone(), executable, factory.supported_tasks()));
            Arc::from(runtime)
        }
        other => return Err(format!("unknown provider: {other}")),
    };
    let accept: Arc<cfa4_ai_service::api::AcceptLicense> = {
        let reg = registry.clone();
        Arc::new(move |id: &str| reg.accept_license(id))
    };
    tokio_rt.spawn(cfa4_ai_service::database::record_at_start(hardware.clone()));
    // ONNX jobs: the existing database, the packaged worker and, if set, the ONNX Runtime library.
    let worker_env =
        ["ORT_DYLIB_PATH", "ORT_DYLIB_SHA256", "HOME", "XDG_CACHE_HOME"].iter().filter_map(|k| std::env::var(k).ok().map(|v| ((*k).to_owned(), v))).collect();
    let worker = PathBuf::from(arg(&args, "--onnx-worker").unwrap_or_else(|| ONNX_WORKER.to_owned()));
    let mut onnx = OnnxJobs::new(cfa4_store::StoreConfig::load().ok(), worker, worker_env).with_allowed_gpus(allowed.unwrap_or_default());
    if let Some(root) = engine_files::default_root() {
        onnx = onnx.with_engine_cache(root, engine_files::tensorrt_version());
    }
    let onnx = Arc::new(onnx);
    let recon_worker = PathBuf::from(arg(&args, "--recon-worker").unwrap_or_else(|| RECON_WORKER.to_owned()));
    let recon = Arc::new(ReconJobs::new(cfa4_store::StoreConfig::load().ok(), recon_worker, onnx.turn(), job_locks));
    let recovering = recon.clone();
    tokio_rt.spawn(async move {
        if let Err(e) = recovering.recover().await {
            eprintln!("cfa4-ai-service: interrupted reconstructions were not closed: {e}");
        }
    });
    let service = Arc::new(Service {
        runtime,
        registry,
        accept_license: accept,
        hardware,
        rt: tokio_rt.handle().clone(),
        jobs: Default::default(),
        onnx,
        recon: recon.clone(),
    });
    let handler: Arc<Handler> = Arc::new(move |req| service.handle(&req));
    let listener = server::bind_loopback(port).map_err(|e| e.to_string())?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?.port();
    println!("{}", ready_line(bound));
    let serving =
        std::thread::Builder::new().name("ai-service-accept".into()).spawn(move || server::serve(&listener, &token, &handler)).map_err(|e| e.to_string())?;
    // Parent gone (stdin EOF) => stop. Dropping the runtime stops the child service.
    let mut sink = [0u8; 256];
    let mut stdin = std::io::stdin();
    while stdin.read(&mut sink).is_ok_and(|n| n > 0) {}
    drop(serving);
    // A reconstruction may run for hours, and dropping the runtime would wait for it. Leaving the
    // process closes the worker's input, which stops the engine; the next start closes the job.
    if recon.busy() {
        std::process::exit(0);
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("cfa4-ai-service: {e}");
        std::process::exit(2);
    }
}
