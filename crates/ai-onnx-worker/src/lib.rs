//! CFA4 ONNX worker (AI-F2 WP3; layer L4; no network, no `unsafe`).
//!
//! The worker side of the `cfa4-ai-workers` protocol: [`serve`] reads `run`/`cancel`/`shutdown`
//! lines and answers `ready`, `result` or `error` lines. A `run` input is one dense `f32` tensor
//! and the model file it runs on:
//!
//! ```json
//! {"modelPath": "/…/model.onnx", "modelSha256": "<64 hex>", "licenseAccepted": true,
//!  "shape": [1, 4], "data": [1.0, -2.0, 3.0, -4.0]}
//! ```
//!
//! A large tensor travels as a file: `"dataFile": {"path": "/…/x.f32", "sha256": "<64 hex>"}` instead of
//! `data`, and with `"outputDir": "/…"` the result is `{"shape": …, "dataFile": {"path", "sha256", "bytes"}}`.
//! The host owns both places and removes the files.
//!
//! Rules kept here:
//! - the model file is read **once** into memory, its SHA-256 is checked against `modelSha256`
//!   and the same bytes are loaded (no check-then-use gap); a mismatch is `model_integrity`;
//! - `licenseAccepted` must be `true`, else `license_missing`. The worker cannot know the user's
//!   acceptance itself: the Job Manager sets the flag only from the stored acceptance (`ai.license_acceptance`);
//! - every number from the input is hostile: the shape product is checked, element count and model
//!   size are bounded, unknown fields are refused (`invalid_request`);
//! - without a `provider` the model runs on the CPU with tract; the loaded plan stays resident for the next run on the same hash;
//! - with the `onnxruntime` feature a `provider` of `"cpu"` runs the same model on ONNX Runtime (ADR-0021,
//!   `ORT_DYLIB_PATH`, loaded at run time, never downloaded). `"cuda"`, `"tensorrt"` and `"migraphx"` register only that
//!   execution provider with `error_on_failure`: where the library or the machine cannot offer it the answer is
//!   `invalid_request`, never a silent run on the CPU (the provider is the ACS `plan()` decision, the worker only executes it);
//! - with the `openvino` feature a `provider` of `"openvino"` (Intel GPU) or `"openvino-cpu"` runs an ONNX or
//!   OpenVINO IR model (`weights` for the IR) on that device only (ADR-0033, `OPENVINO_LIB_PATH`);
//! - the worker never opens a socket and never downloads a model.
//!
//! A `result` is `{"shape": …, "data": …, "report": …}`; `report` is the
//! [`ExecutionReport`] of the run (MR-25): the backend, the device asked for and used, the model hash and
//! the measured times. A value the worker cannot measure is `null`. A failed run answers an `error` line,
//! which carries no report; the host writes that one.
//!
//! A `cancel` line that arrives while a run is in progress is read after the result and ignored:
//! the tensor runs are short, a mid-run abort belongs to the larger workers (the supervisor
//! kills after its grace period).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::io::{BufRead, Cursor, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Instant;

use cfa4_ai_runtime_api::{BackendKind, DevicePreference, ExecutionReport};
use cfa4_ai_workers::{FailureKind, FromWorker, MAX_LINE, PROTOCOL, ToWorker};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tract_onnx::prelude::*;

mod files;
#[cfg(feature = "onnxruntime")]
mod gpu_package;
#[cfg(any(feature = "onnxruntime", feature = "openvino"))]
mod library;
#[cfg(feature = "openvino")]
mod openvino_backend;
#[cfg(feature = "onnxruntime")]
mod ort_backend;

/// Largest model file accepted, in bytes.
pub const MAX_MODEL_BYTES: u64 = 1024 * 1024 * 1024;
/// Most elements in one input or output tensor.
pub const MAX_ELEMENTS: usize = 16 * 1024 * 1024;
/// Most dimensions of a tensor.
pub const MAX_RANK: usize = 8;

type Plan = Arc<TypedSimplePlan>;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OnnxInput {
    model_path: String,
    model_sha256: String,
    license_accepted: bool,
    shape: Vec<usize>,
    /// The values in the line; exactly one of `data` and `dataFile` is given.
    #[serde(default)]
    data: Option<Vec<f32>>,
    #[serde(default)]
    data_file: Option<files::TensorFile>,
    /// Where the output is written as a file; absent means it is sent in the line.
    #[serde(default)]
    output_dir: Option<String>,
    /// The registry id of the model, for the report; absent means the report names it by its hash.
    #[serde(default)]
    model_id: Option<String>,
    /// Which runtime executes the model; absent means the tract CPU path.
    #[serde(default)]
    provider: Option<Provider>,
    /// The weights of an OpenVINO IR model; only with an `openvino` provider.
    #[serde(default)]
    weights: Option<files::TensorFile>,
    /// TensorRT only: an existing absolute directory where the compiled engine is saved and reloaded (the host
    /// picks it from the `ai.engine_cache` key). Absent means no engine cache; the report says so.
    #[serde(default)]
    engine_cache_dir: Option<String>,
}

/// The execution provider a job asks for (the Job Manager takes it from the ACS `plan()`; the worker only executes it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Provider {
    Cpu,
    Cuda,
    Tensorrt,
    Migraphx,
    /// OpenVINO on an Intel GPU.
    Openvino,
    /// OpenVINO on the CPU.
    OpenvinoCpu,
}

impl Provider {
    /// The device a report names: this worker always uses the first device of a GPU provider.
    fn device(provider: Option<Self>) -> (&'static str, DevicePreference, &'static str) {
        match provider {
            None => ("tract", DevicePreference::CpuOnly, "cpu"),
            Some(Self::Cpu) => ("onnxruntime", DevicePreference::CpuOnly, "cpu"),
            Some(Self::Cuda) => ("onnxruntime", DevicePreference::Backend(BackendKind::Cuda), "cuda:0"),
            // The same CUDA device; the backend name keeps the two NVIDIA paths apart in the report.
            Some(Self::Tensorrt) => ("onnxruntime-tensorrt", DevicePreference::Backend(BackendKind::Cuda), "cuda:0"),
            Some(Self::Migraphx) => ("onnxruntime", DevicePreference::Backend(BackendKind::Rocm), "rocm:0"),
            Some(Self::Openvino) => ("openvino", DevicePreference::Backend(BackendKind::Other { name: "openvino".into() }), "gpu:0"),
            Some(Self::OpenvinoCpu) => ("openvino", DevicePreference::CpuOnly, "cpu"),
        }
    }
}

/// What ran: the CPU fallback is off for a GPU provider, so the device asked for is the device used.
fn report(input: &OnnxInput, load_ms: Option<u64>, inference_ms: u64) -> ExecutionReport {
    let (backend, requested, used) = Provider::device(input.provider);
    let model_id = input.model_id.clone().unwrap_or_else(|| input.model_sha256.clone());
    let mut report = ExecutionReport::new(backend, model_id);
    report.model_sha256 = Some(input.model_sha256.clone());
    report.device_requested = Some(requested);
    report.device_used = Some(used.to_owned());
    report.compile_ms = load_ms;
    report.inference_ms = Some(inference_ms);
    if input.provider == Some(Provider::Tensorrt) {
        report.diagnostics.push(match &input.engine_cache_dir {
            Some(dir) => format!("TensorRT engine cache: {dir}"),
            None => "TensorRT engine cache: off (no engineCacheDir); the engine is compiled on every load".to_owned(),
        });
    }
    report
}

fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A failure of one run, in the Job Manager's terms.
#[derive(Debug, PartialEq, Eq)]
pub struct RunError {
    pub kind: FailureKind,
    pub message: String,
}

fn err(kind: FailureKind, message: impl Into<String>) -> RunError {
    RunError { kind, message: message.into() }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The element count of `shape`, or an error: no zero or overflowing dimension, rank and count bounded.
fn element_count(shape: &[usize]) -> Result<usize, RunError> {
    if shape.is_empty() || shape.len() > MAX_RANK {
        return Err(err(FailureKind::InvalidRequest, format!("shape needs 1..={MAX_RANK} dimensions")));
    }
    let mut n: usize = 1;
    for &d in shape {
        if d == 0 {
            return Err(err(FailureKind::InvalidRequest, "a dimension of zero"));
        }
        n = n.checked_mul(d).filter(|&n| n <= MAX_ELEMENTS).ok_or_else(|| err(FailureKind::InvalidRequest, format!("more than {MAX_ELEMENTS} elements")))?;
    }
    Ok(n)
}

/// The loaded model of the last run.
enum Engine {
    Tract(Plan),
    #[cfg(feature = "onnxruntime")]
    Ort(ort_backend::OrtSession),
    #[cfg(feature = "openvino")]
    Openvino(openvino_backend::OpenvinoSession),
}

/// A worker: holds the engine of the last model resident.
#[derive(Default)]
pub struct OnnxWorker {
    resident: Option<(String, Vec<usize>, Option<Provider>, Engine)>,
}

impl OnnxWorker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs one job's input; the output is `{"shape": [...], "data": [...], "report": {...}}`, or `dataFile` in place of `data` with `outputDir`.
    pub fn run(&mut self, input: &Value) -> Result<Value, RunError> {
        let mut input: OnnxInput = serde_json::from_value(input.clone()).map_err(|e| err(FailureKind::InvalidRequest, format!("input: {e}")))?;
        if !input.license_accepted {
            return Err(err(FailureKind::LicenseMissing, "the model's terms are not accepted"));
        }
        if !is_sha256(&input.model_sha256) {
            return Err(err(FailureKind::InvalidRequest, "modelSha256 must be 64 lowercase hex characters"));
        }
        let count = element_count(&input.shape)?;
        let data = match (input.data.take(), &input.data_file) {
            (Some(data), None) if data.len() == count => data,
            (Some(_), None) => return Err(err(FailureKind::InvalidRequest, "data does not fill the shape")),
            (None, Some(file)) => files::read(file, count)?,
            _ => return Err(err(FailureKind::InvalidRequest, "give either data or dataFile")),
        };
        let output_dir = input.output_dir.as_deref().map(files::output_dir).transpose()?;
        check_provider(input.provider)?;
        if input.weights.is_some() && !matches!(input.provider, Some(Provider::Openvino | Provider::OpenvinoCpu)) {
            return Err(err(FailureKind::InvalidRequest, "weights are only for an `openvino` provider"));
        }
        // the weights are part of what is loaded, so they are part of what stays resident
        let loaded = format!("{}{}", input.model_sha256, input.weights.as_ref().map_or("", |w| w.sha256()));
        let resident = matches!(&self.resident, Some((sha, shape, provider, _)) if *sha == loaded && *shape == input.shape && *provider == input.provider);
        // the time to build the runnable model; unknown (absent) when the model was already resident
        let mut load_ms = None;
        if !resident {
            let started = Instant::now();
            let engine = load(&input)?;
            load_ms = Some(elapsed_ms(started));
            self.resident = Some((loaded, input.shape.clone(), input.provider, engine));
        }
        let Some((_, _, _, engine)) = &mut self.resident else {
            return Err(err(FailureKind::WorkerCrash, "no resident model"));
        };
        let started = Instant::now();
        let (shape, data) = match engine {
            Engine::Tract(plan) => run_tract(plan, &input.shape, &data)?,
            #[cfg(feature = "onnxruntime")]
            Engine::Ort(session) => session.run(&input.shape, &data).map_err(|e| err(FailureKind::WorkerCrash, format!("inference: {e}")))?,
            #[cfg(feature = "openvino")]
            Engine::Openvino(session) => session.run(&input.shape, &data).map_err(|e| err(FailureKind::WorkerCrash, format!("inference: {e}")))?,
        };
        let inference_ms = elapsed_ms(started);
        if data.len() > MAX_ELEMENTS || data.iter().any(|v| !v.is_finite()) {
            return Err(err(FailureKind::WorkerCrash, "the output is too large or not finite"));
        }
        let report = report(&input, load_ms, inference_ms);
        match output_dir {
            Some(dir) => Ok(json!({ "shape": shape, "dataFile": files::write(&dir, &data)?, "report": report })),
            None => Ok(json!({ "shape": shape, "data": data, "report": report })),
        }
    }
}

/// Refuses a provider this build cannot run, with a message that says why; never falls back to another one.
fn check_provider(provider: Option<Provider>) -> Result<(), RunError> {
    let missing = match provider {
        None => None,
        Some(Provider::Openvino | Provider::OpenvinoCpu) => {
            (!cfg!(feature = "openvino")).then_some("OpenVINO providers need the `openvino` build of the worker")
        }
        Some(Provider::Cpu) => (!cfg!(feature = "onnxruntime")).then_some("provider cpu needs the `onnxruntime` build of the worker"),
        Some(Provider::Cuda | Provider::Tensorrt | Provider::Migraphx) => {
            (!cfg!(feature = "onnxruntime")).then_some("GPU providers need the `onnxruntime` build of the worker")
        }
    };
    missing.map_or(Ok(()), |m| Err(err(FailureKind::InvalidRequest, m)))
}

fn run_tract(plan: &Plan, shape: &[usize], data: &[f32]) -> Result<(Vec<usize>, Vec<f32>), RunError> {
    let tensor = Tensor::from_shape(shape, data).map_err(|e| err(FailureKind::InvalidRequest, format!("input tensor: {e}")))?;
    let out = plan.run(tvec!(tensor.into())).map_err(|e| err(FailureKind::WorkerCrash, format!("inference: {e:#}")))?;
    let first = out.first().ok_or_else(|| err(FailureKind::WorkerCrash, "the model has no output"))?;
    let view = first.to_plain_array_view::<f32>().map_err(|e| err(FailureKind::WorkerCrash, format!("output is not f32: {e:#}")))?;
    Ok((view.shape().to_vec(), view.iter().copied().collect()))
}

/// Reads the model file once and checks its SHA-256 on the same bytes that are then loaded.
fn read_model(input: &OnnxInput) -> Result<Vec<u8>, RunError> {
    let meta = std::fs::metadata(&input.model_path).map_err(|e| err(FailureKind::ModelIntegrity, format!("model file: {e}")))?;
    if !meta.is_file() || meta.len() > MAX_MODEL_BYTES {
        return Err(err(FailureKind::ModelIntegrity, "the model is not a regular file or is too large"));
    }
    let bytes = std::fs::read(&input.model_path).map_err(|e| err(FailureKind::ModelIntegrity, format!("model file: {e}")))?;
    if bytes.len() as u64 > MAX_MODEL_BYTES {
        return Err(err(FailureKind::ModelIntegrity, "the model is too large"));
    }
    let sha = hex(&Sha256::digest(&bytes));
    if sha != input.model_sha256 {
        return Err(err(FailureKind::ModelIntegrity, "the model file does not match its SHA-256"));
    }
    Ok(bytes)
}

#[cfg(feature = "openvino")]
fn load_openvino(input: &OnnxInput, bytes: &[u8], device: openvino_backend::Device) -> Result<Engine, RunError> {
    let weights = input.weights.as_ref().map(|w| files::read_bytes(w, MAX_MODEL_BYTES)).transpose()?;
    openvino_backend::OpenvinoSession::load(bytes, weights.as_deref(), &input.shape, device).map(Engine::Openvino).map_err(|e| match e {
        openvino_backend::LoadError::Unavailable(m) => err(FailureKind::InvalidRequest, format!("OpenVINO is not available (no fallback): {m}")),
        openvino_backend::LoadError::Model(m) => err(FailureKind::ModelIntegrity, format!("the model cannot be loaded: {m}")),
    })
}

/// The engine-cache directory of a TensorRT job: it must be an existing absolute directory; any other provider refuses one.
fn engine_cache_dir(input: &OnnxInput, provider: Option<Provider>) -> Result<Option<std::path::PathBuf>, RunError> {
    let Some(dir) = input.engine_cache_dir.as_deref() else { return Ok(None) };
    if provider != Some(Provider::Tensorrt) {
        return Err(err(FailureKind::InvalidRequest, "engineCacheDir is only for provider tensorrt"));
    }
    let path = std::path::PathBuf::from(dir);
    if !path.is_absolute() || !path.is_dir() {
        return Err(err(FailureKind::InvalidRequest, "engineCacheDir must be an existing absolute directory"));
    }
    Ok(Some(path))
}

fn load(input: &OnnxInput) -> Result<Engine, RunError> {
    let bytes = read_model(input)?;
    // checked in every build: an `engineCacheDir` is refused unless the job is a TensorRT job
    let cache_dir = engine_cache_dir(input, input.provider)?;
    #[cfg(feature = "openvino")]
    match input.provider {
        Some(Provider::Openvino) => return load_openvino(input, &bytes, openvino_backend::Device::Gpu),
        Some(Provider::OpenvinoCpu) => return load_openvino(input, &bytes, openvino_backend::Device::Cpu),
        _ => {}
    }
    #[cfg(feature = "onnxruntime")]
    if let Some(provider) = input.provider {
        let gpu = match provider {
            Provider::Cpu => None,
            Provider::Cuda => Some(ort_backend::Gpu::Cuda),
            Provider::Tensorrt => Some(ort_backend::Gpu::Tensorrt),
            Provider::Migraphx => Some(ort_backend::Gpu::Migraphx),
            Provider::Openvino | Provider::OpenvinoCpu => {
                return Err(err(FailureKind::InvalidRequest, "OpenVINO providers need the `openvino` build of the worker"));
            }
        };
        return ort_backend::OrtSession::load(&bytes, gpu, cache_dir.as_deref()).map(Engine::Ort).map_err(|e| match e {
            ort_backend::LoadError::ProviderUnavailable(m) => {
                err(FailureKind::InvalidRequest, format!("provider {provider:?} is not available (no CPU fallback): {m}"))
            }
            ort_backend::LoadError::Other(m) => err(FailureKind::ModelIntegrity, format!("the model cannot be loaded: {m}")),
        });
    }
    #[cfg(not(feature = "onnxruntime"))]
    let _ = cache_dir;
    let build = || -> TractResult<Plan> {
        tract_onnx::onnx()
            .model_for_read(&mut Cursor::new(&bytes))?
            .with_input_fact(0, f32::fact(input.shape.clone()).into())?
            .into_optimized()?
            .into_runnable()
    };
    build().map(Engine::Tract).map_err(|e| err(FailureKind::ModelIntegrity, format!("the model cannot be loaded: {e:#}")))
}

fn send<W: Write>(w: &mut W, msg: &FromWorker) -> std::io::Result<()> {
    let line = serde_json::to_string(msg).map_err(std::io::Error::other)?;
    writeln!(w, "{line}")?;
    w.flush()
}

/// Reads protocol lines from `input` and writes answers to `output` until `shutdown` or EOF.
/// Returns the process exit code: 0 after `shutdown` or EOF, 2 after a line it cannot parse.
pub fn serve<R: BufRead, W: Write>(input: R, output: &mut W) -> i32 {
    let mut input = input;
    if send(output, &FromWorker::Ready { protocol: PROTOCOL }).is_err() {
        return 1;
    }
    let mut worker = OnnxWorker::new();
    let mut line = String::new();
    loop {
        line.clear();
        // bounded read: never more than MAX_LINE bytes of one line
        let mut limited = std::io::Read::take(&mut input, MAX_LINE as u64 + 1);
        match limited.read_line(&mut line) {
            Ok(0) | Err(_) => return 0,
            Ok(_) if line.len() > MAX_LINE => return 2,
            Ok(_) => {}
        }
        match serde_json::from_str::<ToWorker>(line.trim_end()) {
            Ok(ToWorker::Shutdown) => return 0,
            Ok(ToWorker::Cancel) => {}
            Ok(ToWorker::Run { input: job_input, .. }) => {
                let answer = match catch_unwind(AssertUnwindSafe(|| worker.run(&job_input))) {
                    Ok(Ok(output)) => FromWorker::Result { output },
                    Ok(Err(e)) => FromWorker::Error { kind: e.kind, message: e.message },
                    Err(_) => FromWorker::Error { kind: FailureKind::WorkerCrash, message: "the worker panicked".into() },
                };
                if send(output, &answer).is_err() {
                    return 1;
                }
            }
            Err(_) => return 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(input: &str) -> (i32, Vec<String>) {
        let mut out = Vec::new();
        let code = serve(input.as_bytes(), &mut out);
        (code, String::from_utf8(out).unwrap().lines().map(str::to_owned).collect())
    }

    #[test]
    fn announces_ready_and_stops_on_shutdown_or_eof() {
        let (code, out) = lines("{\"type\":\"shutdown\"}\n");
        assert_eq!(code, 0);
        assert_eq!(out, vec![r#"{"type":"ready","protocol":1}"#]);
        assert_eq!(lines("").0, 0);
    }

    #[test]
    fn an_idle_cancel_is_ignored_and_a_bad_line_ends_the_worker() {
        let (code, out) = lines("{\"type\":\"cancel\"}\n{\"type\":\"shutdown\"}\n");
        assert_eq!((code, out.len()), (0, 1));
        assert_eq!(lines("garbage\n").0, 2);
        assert_eq!(lines("{\"type\":\"run\"}\n").0, 2);
        assert_eq!(lines(&format!("{}\n", "a".repeat(MAX_LINE + 10))).0, 2);
    }

    #[test]
    fn a_run_without_acceptance_answers_an_error_line_and_keeps_serving() {
        let run = r#"{"type":"run","jobId":"j","seed":1,"params":{},"input":{"modelPath":"/x","modelSha256":"0000000000000000000000000000000000000000000000000000000000000000","licenseAccepted":false,"shape":[1],"data":[1.0]}}"#;
        let (code, out) = lines(&format!("{run}\n{{\"type\":\"shutdown\"}}\n"));
        assert_eq!(code, 0);
        assert!(out[1].contains(r#""kind":"license_missing""#), "{}", out[1]);
    }

    #[test]
    fn a_report_names_the_backend_and_the_device_that_was_asked_for() {
        let mut input: OnnxInput =
            serde_json::from_value(json!({"modelPath": "/x", "modelSha256": "ab", "licenseAccepted": true, "shape": [1], "data": [1.0]})).unwrap();
        let cpu = report(&input, Some(3), 1);
        assert_eq!((cpu.backend.as_str(), cpu.device_used.as_deref(), cpu.compile_ms), ("tract", Some("cpu"), Some(3)));
        assert_eq!(cpu.model_id, "ab");
        assert!(cpu.validate().is_ok() && cpu.peak_vram_bytes.is_none() && cpu.fallback.is_none());
        input.provider = Some(Provider::Cuda);
        input.model_id = Some("segmenter".into());
        let cuda = report(&input, None, 2);
        assert_eq!((cuda.backend.as_str(), cuda.device_used.as_deref()), ("onnxruntime", Some("cuda:0")));
        assert_eq!(cuda.device_requested, Some(DevicePreference::Backend(BackendKind::Cuda)));
        assert_eq!((cuda.model_id.as_str(), cuda.compile_ms), ("segmenter", None));
        input.provider = Some(Provider::Tensorrt);
        let trt = report(&input, None, 2);
        assert_eq!((trt.backend.as_str(), trt.device_used.as_deref()), ("onnxruntime-tensorrt", Some("cuda:0")));
    }

    #[test]
    fn an_engine_cache_dir_is_for_tensorrt_and_must_be_an_existing_absolute_directory() {
        let mut input: OnnxInput =
            serde_json::from_value(json!({"modelPath": "/x", "modelSha256": "ab", "licenseAccepted": true, "shape": [1], "data": [1.0]})).unwrap();
        assert_eq!(engine_cache_dir(&input, Some(Provider::Tensorrt)).unwrap(), None);
        input.engine_cache_dir = Some("/tmp".into());
        assert_eq!(engine_cache_dir(&input, Some(Provider::Tensorrt)).unwrap(), Some(std::path::PathBuf::from("/tmp")));
        assert_eq!(engine_cache_dir(&input, Some(Provider::Cuda)).unwrap_err().kind, FailureKind::InvalidRequest);
        for bad in ["relative/dir", "/no/such/dir/for/mr19"] {
            input.engine_cache_dir = Some(bad.into());
            assert_eq!(engine_cache_dir(&input, Some(Provider::Tensorrt)).unwrap_err().kind, FailureKind::InvalidRequest, "{bad}");
        }
    }

    #[test]
    fn shape_arithmetic_cannot_overflow_or_allocate_without_bound() {
        assert!(element_count(&[usize::MAX, 2]).is_err());
        assert!(element_count(&[MAX_ELEMENTS + 1]).is_err());
        assert!(element_count(&[1; MAX_RANK + 1]).is_err());
        assert_eq!(element_count(&[2, 3]).unwrap(), 6);
    }
}
