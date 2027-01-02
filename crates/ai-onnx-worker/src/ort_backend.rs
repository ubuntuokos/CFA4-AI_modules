//! ONNX Runtime backend (CFA4-AI-ONNX-WORKER-001 X1, ADR-0021). Compiled only with the `onnxruntime` feature.
//!
//! The `ort` crate is pinned to one release candidate and loads `libonnxruntime` at run time from
//! `ORT_DYLIB_PATH`: nothing is downloaded or linked at build time. The worker has no `unsafe` of its own.
//!
//! The library is checked before it is loaded (X2): its SHA-256 must equal `ORT_DYLIB_SHA256`
//! (`packaging/onnxruntime-version.env`, `CFA4_ONNXRUNTIME_LIB_SHA256`). The file is opened once, hashed
//! through that handle and loaded through `/proc/self/fd/N` of the same handle, so the checked file is
//! the loaded file (no check-then-use gap on the path).
//!
//! ONNX Runtime looks for its provider libraries (CUDA, TensorRT) next to the path it was loaded from, so
//! the pinned GPU package cannot be loaded that way: its library and providers are copied into the user's
//! private cache, checked there and loaded by path ([`crate::gpu_package`], MR-29 a).

use std::os::fd::AsRawFd;
use std::sync::OnceLock;

use crate::gpu_package;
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
            let path = std::path::Path::new(&path);
            if let Some(package) = gpu_package::pinned().filter(|p| p.is_library(&want)) {
                return load(&package.stage(path, &gpu_package::cache_root()?)?.to_string_lossy());
            }
            let lib = open_checked(path, &want, "ONNX Runtime library", "ORT_DYLIB_SHA256")?;
            let env = load(&format!("/proc/self/fd/{}", lib.as_raw_fd()));
            drop(lib);
            env
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn load(path: &str) -> Result<Environment, String> {
    ort::init_from(path).map_err(|e| e.to_string())?.build().map_err(|e| e.to_string())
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
        if let Some(gpu) = gpu {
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
