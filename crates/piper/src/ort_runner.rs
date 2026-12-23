//! ONNX Runtime inference for a Piper voice (feature `ort`).
//!
//! The runtime library is **not bundled**: it is loaded at run time from the path in
//! `ORT_DYLIB_PATH` (the user installs ONNX Runtime; CFA4 distributes no models or
//! runtimes). A missing or incompatible library is a [`PiperError::Inference`], never
//! a silent switch to another engine.

use crate::{PiperError, VoiceConfig};
use ndarray::{Array1, Array2};
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;
use std::sync::OnceLock;

/// One ONNX Runtime environment per process (the library allows only one).
static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();

fn environment() -> Result<&'static ort::environment::Environment, PiperError> {
    let lib = std::env::var_os("ORT_DYLIB_PATH")
        .ok_or_else(|| PiperError::Inference("ORT_DYLIB_PATH is not set (install ONNX Runtime and point it at libonnxruntime.so)".into()))?;
    ENV.get_or_init(|| {
        let builder = ort::init_from(&lib).map_err(|e| e.to_string())?;
        builder.with_name("cfa4-piper").build().map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| PiperError::Inference(e.clone()))
}

/// A loaded Piper voice.
pub struct OrtVoice {
    session: Session,
    /// The voice settings.
    pub config: VoiceConfig,
}

fn err<E: std::fmt::Display>(e: E) -> PiperError {
    PiperError::Inference(e.to_string())
}

impl OrtVoice {
    /// Loads `<model>.onnx` with the voice `config`; `threads` is the intra-op thread count (1-64).
    ///
    /// # Errors
    /// [`PiperError::Inference`] when the runtime library or the model cannot be loaded.
    pub fn load(model: &Path, config: VoiceConfig, threads: usize) -> Result<Self, PiperError> {
        let env = environment()?;
        let session = Session::builder(env).map_err(err)?.with_intra_threads(threads.clamp(1, 64)).map_err(err)?.commit_from_file(model).map_err(err)?;
        Ok(Self { session, config })
    }

    /// Synthesizes one sentence of phoneme ids into mono PCM samples in `[-1, 1]`
    /// at [`VoiceConfig::sample_rate`]. `speaker` is only used by multi-speaker voices.
    ///
    /// # Errors
    /// [`PiperError::Inference`].
    pub fn synthesize(&mut self, ids: &[i64], speaker: Option<i64>) -> Result<Vec<f32>, PiperError> {
        let n = ids.len();
        let input = Tensor::from_array(Array2::from_shape_vec((1, n), ids.to_vec()).map_err(err)?).map_err(err)?;
        let lengths = Tensor::from_array(Array1::from_vec(vec![i64::try_from(n).map_err(err)?])).map_err(err)?;
        let scales = Tensor::from_array(Array1::from_vec(vec![self.config.noise_scale, self.config.length_scale, self.config.noise_w])).map_err(err)?;
        let outputs = if self.config.num_speakers > 1 {
            let sid = Tensor::from_array(Array1::from_vec(vec![speaker.unwrap_or(0)])).map_err(err)?;
            self.session.run(ort::inputs!["input" => input, "input_lengths" => lengths, "scales" => scales, "sid" => sid]).map_err(err)?
        } else {
            self.session.run(ort::inputs!["input" => input, "input_lengths" => lengths, "scales" => scales]).map_err(err)?
        };
        let (_, data) = outputs[0].try_extract_tensor::<f32>().map_err(err)?;
        Ok(data.to_vec())
    }
}
