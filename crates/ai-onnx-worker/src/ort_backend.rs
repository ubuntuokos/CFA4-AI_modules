//! ONNX Runtime backend (CFA4-AI-ONNX-WORKER-001 X1, ADR-0021). Compiled only with the `onnxruntime` feature.
//!
//! The `ort` crate is pinned to one release candidate and loads `libonnxruntime` at run time from
//! `ORT_DYLIB_PATH`: nothing is downloaded or linked at build time. The worker has no `unsafe` of its own.

use std::sync::OnceLock;

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;

/// The process-wide ONNX Runtime environment is created once; the result of that attempt is kept.
static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();

fn init() -> Result<&'static Environment, String> {
    ENVIRONMENT
        .get_or_init(|| {
            let path = std::env::var_os("ORT_DYLIB_PATH").ok_or("ORT_DYLIB_PATH is not set")?;
            ort::init_from(path).map_err(|e| e.to_string())?.build().map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// A loaded model on ONNX Runtime.
pub struct OrtSession(Session);

impl OrtSession {
    /// Loads the already hash-checked model bytes.
    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        let env = init()?;
        Session::builder(env).map_err(|e| e.to_string())?.commit_from_memory(bytes).map(Self).map_err(|e| e.to_string())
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
