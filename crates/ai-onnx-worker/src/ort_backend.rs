//! ONNX Runtime backend (CFA4-AI-ONNX-WORKER-001 X1, ADR-0021). Compiled only with the `onnxruntime` feature.
//!
//! The `ort` crate is pinned to one release candidate and loads `libonnxruntime` at run time from
//! `ORT_DYLIB_PATH`: nothing is downloaded or linked at build time. The worker has no `unsafe` of its own.
//!
//! The library is checked before it is loaded (X2): its SHA-256 must equal `ORT_DYLIB_SHA256`
//! (`packaging/onnxruntime-version.env`, `CFA4_ONNXRUNTIME_LIB_SHA256`). The file is opened once, hashed
//! through that handle and loaded through `/proc/self/fd/N` of the same handle, so the checked file is
//! the loaded file (no check-then-use gap on the path).

use std::os::fd::AsRawFd;
use std::sync::OnceLock;

use crate::library::open_checked;

use ort::environment::Environment;
use ort::ep;
use ort::session::Session;
use ort::value::Tensor;

/// The process-wide ONNX Runtime environment is created once; the result of that attempt is kept.
static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();

fn init() -> Result<&'static Environment, String> {
    ENVIRONMENT
        .get_or_init(|| {
            let path = std::env::var_os("ORT_DYLIB_PATH").ok_or("ORT_DYLIB_PATH is not set")?;
            let want = std::env::var("ORT_DYLIB_SHA256").map_err(|_| "ORT_DYLIB_SHA256 is not set (the pinned hash of the library)".to_string())?;
            let lib = open_checked(std::path::Path::new(&path), &want, "ONNX Runtime library", "ORT_DYLIB_SHA256")?;
            let handle = format!("/proc/self/fd/{}", lib.as_raw_fd());
            let env = ort::init_from(handle).map_err(|e| e.to_string())?.build().map_err(|e| e.to_string());
            drop(lib);
            env
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The name the MIGraphX plugin registers under.
const MIGRAPHX_EP: &str = "MIGraphXExecutionProvider";

/// The plugin is registered once per process; the result of that attempt is kept.
static MIGRAPHX_PLUGIN: OnceLock<Result<(), String>> = OnceLock::new();

/// AMD ships MIGraphX for ROCm 10 as a separate plugin library (`onnxruntime-ep-migraphx`, MR-05).
/// With `ORT_MIGRAPHX_EP_PATH` set it is checked against `ORT_MIGRAPHX_EP_SHA256` and registered;
/// without it the provider built into the user's ONNX Runtime is used. The library is loaded by its
/// path, because the libraries it needs are found relative to it.
fn migraphx_plugin(env: &Environment) -> Option<Result<(), String>> {
    let path = std::path::PathBuf::from(std::env::var_os("ORT_MIGRAPHX_EP_PATH")?);
    Some(
        MIGRAPHX_PLUGIN
            .get_or_init(|| {
                if !path.is_absolute() {
                    return Err("ORT_MIGRAPHX_EP_PATH must be the full path of the plugin library".into());
                }
                let want = std::env::var("ORT_MIGRAPHX_EP_SHA256").map_err(|_| "ORT_MIGRAPHX_EP_SHA256 is not set (the pinned hash of the plugin)")?;
                open_checked(&path, &want, "MIGraphX plugin", "ORT_MIGRAPHX_EP_SHA256")?;
                env.register_ep_library(MIGRAPHX_EP, &path).map_err(|e| e.to_string())
            })
            .clone(),
    )
}

/// A loaded model on ONNX Runtime.
pub struct OrtSession(Session);

/// Why a load failed: the execution provider cannot be used here, or the library/model is at fault.
pub enum LoadError {
    /// The asked-for GPU provider is not available in this library or on this machine. No fallback is tried.
    ProviderUnavailable(String),
    Other(String),
}

/// An execution provider other than the CPU.
#[derive(Clone, Copy)]
pub enum Gpu {
    Cuda,
    Tensorrt,
    Migraphx,
}

impl OrtSession {
    /// Loads the already hash-checked model bytes; `gpu` registers that provider with `error_on_failure`
    /// and turns ONNX Runtime's implicit CPU fallback off, so a missing driver or library, or a node the
    /// provider cannot run, is an error and never a silent run on the CPU.
    pub fn load(bytes: &[u8], gpu: Option<Gpu>, engine_cache_dir: Option<&std::path::Path>) -> Result<Self, LoadError> {
        let env = init().map_err(LoadError::Other)?;
        let mut builder = Session::builder(env).map_err(|e| LoadError::Other(e.to_string()))?;
        let plugin = match gpu {
            Some(Gpu::Migraphx) => migraphx_plugin(env),
            _ => None,
        };
        if let Some(registered) = plugin {
            registered.map_err(LoadError::ProviderUnavailable)?;
            // the first device the plugin offers; the report names it `rocm:0`
            let device = env.devices().find(|d| d.ep().is_ok_and(|name| name == MIGRAPHX_EP));
            let device = device.ok_or_else(|| LoadError::ProviderUnavailable("the MIGraphX plugin offers no device".into()))?;
            builder = builder.with_devices([device], None).map_err(|e| LoadError::ProviderUnavailable(e.to_string()))?;
            builder = builder.with_disable_cpu_fallback().map_err(|e| LoadError::Other(e.to_string()))?;
        } else if let Some(gpu) = gpu {
            let provider = match gpu {
                Gpu::Cuda => ep::CUDA::default().build().error_on_failure(),
                // FP32 is fixed, so the result can be compared with the reference. The compiled engine is saved
                // and reloaded only in the directory the host names (`engineCacheDir`, plan chapter 11; the host
                // owns the key, the 0700 mode and the size limit); without one the provider compiles on every load.
                Gpu::Tensorrt => {
                    let trt = ep::TensorRT::default().with_fp16(false);
                    match engine_cache_dir {
                        Some(dir) => trt.with_engine_cache(true).with_engine_cache_path(dir.to_string_lossy()),
                        None => trt,
                    }
                    .build()
                    .error_on_failure()
                }
                Gpu::Migraphx => ep::MIGraphX::default().build().error_on_failure(),
            };
            builder = builder.with_execution_providers([provider]).map_err(|e| LoadError::ProviderUnavailable(e.to_string()))?;
            // `session.disable_cpu_ep_fallback`: `error_on_failure` only covers the registration.
            builder = builder.with_disable_cpu_fallback().map_err(|e| LoadError::Other(e.to_string()))?;
        }
        builder.commit_from_memory(bytes).map(Self).map_err(|e| LoadError::Other(e.to_string()))
    }

    /// Runs one `f32` tensor through the model and returns the first output's shape and data.
    pub fn run(&mut self, shape: &[usize], data: &[f32]) -> Result<(Vec<usize>, Vec<f32>), String> {
        let dims = shape.iter().map(|&d| i64::try_from(d).map_err(|_| "dimension too large".to_string())).collect::<Result<Vec<i64>, String>>()?;
        let tensor = Tensor::from_array((dims, data.to_vec())).map_err(|e| e.to_string())?;
        let outputs = self.0.run(ort::inputs![tensor]).map_err(|e| e.to_string())?;
        let first = outputs.iter().next().ok_or("the model has no output")?.1;
        let (out_shape, out_data) = first.try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        let out_shape =
            out_shape.iter().map(|&d| usize::try_from(d).map_err(|_| "negative output dimension".to_string())).collect::<Result<Vec<usize>, String>>()?;
        Ok((out_shape, out_data.to_vec()))
    }
}
