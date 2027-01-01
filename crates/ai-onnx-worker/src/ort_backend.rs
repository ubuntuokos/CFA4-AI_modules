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
//! A GPU build is the one exception: ONNX Runtime looks for its provider libraries in the directory of the
//! path it was loaded from, and `/proc/self/fd/` holds none. When provider libraries sit next to the
//! checked library, it is loaded from its real path, and the mapping of the loaded file must then have the
//! inode of the hashed handle, or the library is not used. The provider libraries are the user's own and
//! have no pinned hash.

/// Largest library accepted, in bytes.
const MAX_LIB_BYTES: u64 = 512 * 1024 * 1024;

use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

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
            let lib = open_checked(Path::new(&path), &want)?;
            let env = load_checked(&lib, Path::new(&path))?.build().map_err(|e| e.to_string());
            drop(lib);
            env
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Provider libraries that mark a GPU build of ONNX Runtime.
const GPU_PROVIDERS: [&str; 3] = ["libonnxruntime_providers_cuda.so", "libonnxruntime_providers_tensorrt.so", "libonnxruntime_providers_migraphx.so"];

/// The real path to load a GPU build from; `None` means loading through the checked handle.
fn gpu_build_path(path: &Path) -> Option<PathBuf> {
    let real = path.canonicalize().ok()?;
    let dir = real.parent()?;
    GPU_PROVIDERS.iter().any(|name| dir.join(name).is_file()).then_some(real)
}

/// Whether `maps` (the text of `/proc/self/maps`) has a mapping of `path` with this inode.
fn maps_has(maps: &str, path: &Path, inode: u64) -> bool {
    maps.lines().any(|line| {
        let mut rest = line;
        let mut fields = [""; 5];
        for field in &mut fields {
            let (head, tail) = rest.trim_start().split_once(' ').unwrap_or((rest.trim_start(), ""));
            (*field, rest) = (head, tail);
        }
        fields[4].parse() == Ok(inode) && Path::new(rest.trim_start()) == path
    })
}

/// Loads the checked library: through its handle, or for a GPU build from its real path with the mapped inode compared.
fn load_checked(lib: &File, path: &Path) -> Result<ort::environment::EnvironmentBuilder, String> {
    let Some(real) = gpu_build_path(path) else {
        return ort::init_from(format!("/proc/self/fd/{}", lib.as_raw_fd())).map_err(|e| e.to_string());
    };
    let inode = lib.metadata().map_err(|e| format!("the ONNX Runtime library: {e}"))?.ino();
    let builder = ort::init_from(&real).map_err(|e| e.to_string())?;
    let maps = std::fs::read_to_string("/proc/self/maps").map_err(|e| format!("the loaded library cannot be checked: {e}"))?;
    if !maps_has(&maps, &real, inode) {
        return Err("the loaded ONNX Runtime library is not the checked file".into());
    }
    Ok(builder)
}

/// Opens the library and checks its size and SHA-256 through the same handle.
fn open_checked(path: &std::path::Path, want: &str) -> Result<File, String> {
    if want.len() != 64 || !want.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err("ORT_DYLIB_SHA256 must be 64 lowercase hex characters".into());
    }
    let mut file = File::open(path).map_err(|e| format!("the ONNX Runtime library cannot be opened: {e}"))?;
    let meta = file.metadata().map_err(|e| format!("the ONNX Runtime library: {e}"))?;
    if !meta.is_file() || meta.len() > MAX_LIB_BYTES {
        return Err("the ONNX Runtime library is not a regular file or is too large".into());
    }
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("the ONNX Runtime library: {e}"))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > MAX_LIB_BYTES {
            return Err("the ONNX Runtime library is too large".into());
        }
        hasher.update(&buf[..n]);
    }
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != want {
        return Err("the ONNX Runtime library does not match its pinned SHA-256".into());
    }
    Ok(file)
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
    pub fn load(bytes: &[u8], gpu: Option<Gpu>) -> Result<Self, LoadError> {
        let env = init().map_err(LoadError::Other)?;
        let mut builder = Session::builder(env).map_err(|e| LoadError::Other(e.to_string()))?;
        if let Some(gpu) = gpu {
            let provider = match gpu {
                Gpu::Cuda => ep::CUDA::default().build().error_on_failure(),
                // FP32 is fixed, so the result can be compared with the reference. No engine cache yet: how the
                // provider saves and reloads an engine has to be proven on the hardware first (plan, chapter 11).
                Gpu::Tensorrt => ep::TensorRT::default().with_fp16(false).build().error_on_failure(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_gpu_build_is_loaded_from_its_real_path() {
        let dir = std::env::temp_dir().join(format!("cfa4-ort-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lib = dir.join("libonnxruntime.so");
        std::fs::write(&lib, b"x").unwrap();
        assert_eq!(gpu_build_path(&lib), None);
        std::fs::write(dir.join("libonnxruntime_providers_shared.so"), b"x").unwrap();
        assert_eq!(gpu_build_path(&lib), None);
        std::fs::write(dir.join("libonnxruntime_providers_tensorrt.so"), b"x").unwrap();
        assert_eq!(gpu_build_path(&lib), Some(lib.canonicalize().unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_mapping_matches_only_with_the_same_path_and_inode() {
        let maps = "7f00-7f01 r-xp 00000000 103:01 42                     /opt/a b/libonnxruntime.so.1\n7f02-7f03 rw-p 00000000 00:00 0 \n";
        let path = Path::new("/opt/a b/libonnxruntime.so.1");
        assert!(maps_has(maps, path, 42));
        assert!(!maps_has(maps, path, 43));
        assert!(!maps_has(maps, Path::new("/opt/a"), 42));
    }
}
