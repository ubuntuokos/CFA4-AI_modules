//! Bounded camera observation input (F1–F3 metrics as JSON). Hostile numbers are refused.

use cfa4_time::Tick;
use serde::{Deserialize, Serialize};

use crate::error::CameraAiError;

/// Most pose / lens samples accepted in one observation.
pub const MAX_SAMPLES: usize = 4096;
/// Largest serialised observation.
pub const MAX_INPUT_BYTES: usize = 256 * 1024;
/// Longest camera or shot id.
pub const MAX_ID: usize = 64;

/// One timed camera sample. Angles are degrees, positions metres, focal length millimetres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Sample {
    /// Sample time in `cfa4_time::Tick`.
    pub tick: i64,
    #[serde(default)]
    pub yaw_deg: f64,
    #[serde(default)]
    pub pitch_deg: f64,
    #[serde(default)]
    pub roll_deg: f64,
    #[serde(default)]
    pub x_m: f64,
    #[serde(default)]
    pub y_m: f64,
    #[serde(default)]
    pub z_m: f64,
    #[serde(default)]
    pub focal_mm: Option<f64>,
    /// Subject centre in normalised frame coordinates (0..1), if tracked.
    #[serde(default)]
    pub subject_x: Option<f64>,
    #[serde(default)]
    pub subject_y: Option<f64>,
    /// Subject height as a fraction of frame height, if known.
    #[serde(default)]
    pub subject_h: Option<f64>,
}

/// Lens / sensor metadata. Missing fields stay missing (BL-8); they are never invented.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LensMeta {
    #[serde(default)]
    pub focal_mm: Option<f64>,
    #[serde(default)]
    pub sensor_width_mm: Option<f64>,
    #[serde(default)]
    pub sensor_height_mm: Option<f64>,
    #[serde(default)]
    pub distortion_k1: Option<f64>,
}

/// One camera observation the five capabilities read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observation {
    pub camera_id: String,
    #[serde(default)]
    pub shot_id: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub samples: Vec<Sample>,
    #[serde(default)]
    pub lens: LensMeta,
    /// Optional reference camera for virtual matching.
    #[serde(default)]
    pub reference: Option<Box<Observation>>,
}

fn finite(name: &'static str, v: f64) -> Result<f64, CameraAiError> {
    if v.is_finite() { Ok(v) } else { Err(CameraAiError::Field(name)) }
}

fn bounded_id(name: &'static str, text: &str) -> Result<(), CameraAiError> {
    if text.is_empty() || text.len() > MAX_ID || !text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')) {
        Err(CameraAiError::Field(name))
    } else {
        Ok(())
    }
}

fn check_opt_unit(name: &'static str, v: Option<f64>) -> Result<(), CameraAiError> {
    if let Some(x) = v {
        finite(name, x)?;
        if !(0.0..=1.0).contains(&x) {
            return Err(CameraAiError::Field(name));
        }
    }
    Ok(())
}

impl Sample {
    fn validate(&self) -> Result<(), CameraAiError> {
        let _ = Tick(self.tick);
        finite("yawDeg", self.yaw_deg)?;
        finite("pitchDeg", self.pitch_deg)?;
        finite("rollDeg", self.roll_deg)?;
        finite("xM", self.x_m)?;
        finite("yM", self.y_m)?;
        finite("zM", self.z_m)?;
        if let Some(f) = self.focal_mm {
            finite("focalMm", f)?;
            if f <= 0.0 || f > 2000.0 {
                return Err(CameraAiError::Field("focalMm"));
            }
        }
        check_opt_unit("subjectX", self.subject_x)?;
        check_opt_unit("subjectY", self.subject_y)?;
        check_opt_unit("subjectH", self.subject_h)?;
        Ok(())
    }
}

impl LensMeta {
    fn validate(&self) -> Result<(), CameraAiError> {
        if let Some(f) = self.focal_mm {
            finite("lens.focalMm", f)?;
            if f <= 0.0 || f > 2000.0 {
                return Err(CameraAiError::Field("lens.focalMm"));
            }
        }
        if let Some(w) = self.sensor_width_mm {
            finite("lens.sensorWidthMm", w)?;
            if w <= 0.0 || w > 100.0 {
                return Err(CameraAiError::Field("lens.sensorWidthMm"));
            }
        }
        if let Some(h) = self.sensor_height_mm {
            finite("lens.sensorHeightMm", h)?;
            if h <= 0.0 || h > 100.0 {
                return Err(CameraAiError::Field("lens.sensorHeightMm"));
            }
        }
        if let Some(k) = self.distortion_k1 {
            finite("lens.distortionK1", k)?;
        }
        Ok(())
    }
}

impl Observation {
    /// Parse hostile JSON with a size bound, then validate every field.
    pub fn parse_json(text: &str) -> Result<Self, CameraAiError> {
        if text.len() > MAX_INPUT_BYTES {
            return Err(CameraAiError::TooLarge);
        }
        let obs: Self = serde_json::from_str(text).map_err(|e| CameraAiError::Invalid(e.to_string()))?;
        obs.validate()?;
        Ok(obs)
    }

    /// Every bound the analyzers rely on.
    pub fn validate(&self) -> Result<(), CameraAiError> {
        bounded_id("cameraId", &self.camera_id)?;
        if let Some(shot) = &self.shot_id {
            bounded_id("shotId", shot)?;
        }
        if let Some(lang) = &self.language {
            crate::language::resolve(Some(lang))?;
        }
        if self.samples.len() > MAX_SAMPLES {
            return Err(CameraAiError::TooLarge);
        }
        for sample in &self.samples {
            sample.validate()?;
        }
        self.lens.validate()?;
        if let Some(reference) = &self.reference {
            if reference.reference.is_some() {
                return Err(CameraAiError::Field("reference"));
            }
            reference.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_observation_is_refused() {
        assert_eq!(Observation::parse_json("{\"cameraId\":\"cam-a\",\"samples\":[{\"tick\":0,\"yawDeg\":1e999}]}").unwrap_err().code(), "CAMAI_INVALID");
        let huge = format!("{{\"cameraId\":\"cam-a\",\"pad\":\"{}\"}}", "x".repeat(MAX_INPUT_BYTES));
        assert_eq!(Observation::parse_json(&huge).unwrap_err().code(), "CAMAI_TOO_LARGE");
        let unknown = r#"{"cameraId":"cam-a","extra":1}"#;
        assert_eq!(Observation::parse_json(unknown).unwrap_err().code(), "CAMAI_INVALID");
        let bad_lang = r#"{"cameraId":"cam-a","language":"xx"}"#;
        assert_eq!(Observation::parse_json(bad_lang).unwrap_err().code(), "CAMAI_LANGUAGE");
    }
}
