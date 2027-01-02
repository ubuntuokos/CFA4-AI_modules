//! Native OpenVINO backend (ADR-0033, plan chapter 16). Compiled only with the `openvino` feature.
//!
//! `libopenvino_c` is loaded at run time from `OPENVINO_LIB_PATH`, after its SHA-256 is checked against
//! `OPENVINO_LIB_SHA256`: nothing is downloaded or linked at build time, and the system search path is
//! never used. The file is loaded by its path, not through the checked handle, because the libraries it
//! needs (`libopenvino`, the device plugins) are found next to it.
//!
//! The device is always named (`GPU` or `CPU`); `AUTO` and `HETERO` are not used, so there is no silent
//! change of device.

use std::path::PathBuf;
use std::sync::OnceLock;

use openvino::{CompiledModel, Core, DeviceType, ElementType, InferRequest, PartialShape, Shape, Tensor};

use crate::library::open_checked;

/// The library is loaded once per process; the result of that attempt is kept.
static LIBRARY: OnceLock<Result<(), String>> = OnceLock::new();

fn init() -> Result<(), String> {
    LIBRARY
        .get_or_init(|| {
            let path = std::env::var_os("OPENVINO_LIB_PATH").map(PathBuf::from).ok_or("OPENVINO_LIB_PATH is not set")?;
            if !path.is_absolute() {
                return Err("OPENVINO_LIB_PATH must be the full path of libopenvino_c".into());
            }
            let want = std::env::var("OPENVINO_LIB_SHA256").map_err(|_| "OPENVINO_LIB_SHA256 is not set (the pinned hash of the library)")?;
            open_checked(&path, &want, "OpenVINO library", "OPENVINO_LIB_SHA256")?;
            openvino_sys::library::load_from(path)
        })
        .clone()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Cpu,
    Gpu,
}

/// A compiled model on one named device. The core and the compiled model live as long as the request.
pub struct OpenvinoSession {
    request: InferRequest,
    _compiled: CompiledModel,
    _core: Core,
}

/// Why a load failed: the library or the device cannot be used here, or the model is at fault.
pub enum LoadError {
    Unavailable(String),
    Model(String),
}

impl OpenvinoSession {
    /// Loads the already hash-checked model bytes (ONNX, or OpenVINO IR with its weights) and compiles
    /// them for `device` with the input fixed to `shape`.
    pub fn load(model: &[u8], weights: Option<&[u8]>, shape: &[usize], device: Device) -> Result<Self, LoadError> {
        init().map_err(LoadError::Unavailable)?;
        let mut core = Core::new().map_err(|e| LoadError::Unavailable(e.to_string()))?;
        let model_error = |e: openvino::InferenceError| LoadError::Model(e.to_string());
        let weights = match weights {
            Some(bytes) => {
                let len = i64::try_from(bytes.len()).map_err(|_| LoadError::Model("the weights are too large".into()))?;
                let mut tensor = Tensor::new(ElementType::U8, &Shape::new(&[len]).map_err(model_error)?).map_err(model_error)?;
                let target = tensor.get_raw_data_mut().map_err(model_error)?;
                if target.len() != bytes.len() {
                    return Err(LoadError::Model("the weights tensor has the wrong size".into()));
                }
                target.copy_from_slice(bytes);
                Some(tensor)
            }
            None => None,
        };
        let mut parsed = core.read_model_from_buffer(model, weights.as_ref()).map_err(model_error)?;
        if parsed.get_inputs_len().map_err(model_error)? != 1 {
            return Err(LoadError::Model("the model must have exactly one input".into()));
        }
        let dims = signed(shape).map_err(LoadError::Model)?;
        let rank = i64::try_from(dims.len()).map_err(|_| LoadError::Model("too many dimensions".into()))?;
        parsed.reshape_single_input(&PartialShape::new_static(rank, &dims).map_err(model_error)?).map_err(model_error)?;
        let name = match device {
            Device::Cpu => DeviceType::CPU,
            Device::Gpu => DeviceType::GPU,
        };
        let compiled = core.compile_model(&parsed, name).map_err(|e| LoadError::Unavailable(e.to_string()))?;
        let request = compiled.create_infer_request().map_err(|e| LoadError::Unavailable(e.to_string()))?;
        Ok(Self { request, _compiled: compiled, _core: core })
    }

    /// Runs one `f32` tensor through the model and returns the first output's shape and data.
    pub fn run(&mut self, shape: &[usize], data: &[f32]) -> Result<(Vec<usize>, Vec<f32>), String> {
        let text = |e: openvino::InferenceError| e.to_string();
        let mut input = Tensor::new(ElementType::F32, &Shape::new(&signed(shape)?).map_err(text)?).map_err(text)?;
        let target = input.get_data_mut::<f32>().map_err(text)?;
        if target.len() != data.len() {
            return Err("the input does not fill the shape".into());
        }
        target.copy_from_slice(data);
        self.request.set_input_tensor(&input).map_err(text)?;
        self.request.infer().map_err(text)?;
        let output = self.request.get_output_tensor_by_index(0).map_err(text)?;
        if output.get_element_type().map_err(text)? != ElementType::F32 {
            return Err("output is not f32".into());
        }
        let dims = output.get_shape().map_err(text)?;
        let dims =
            dims.get_dimensions().iter().map(|&d| usize::try_from(d).map_err(|_| "negative output dimension".to_string())).collect::<Result<Vec<_>, _>>()?;
        Ok((dims, output.get_data::<f32>().map_err(text)?.to_vec()))
    }
}

fn signed(shape: &[usize]) -> Result<Vec<i64>, String> {
    shape.iter().map(|&d| i64::try_from(d).map_err(|_| "dimension too large".to_string())).collect()
}
