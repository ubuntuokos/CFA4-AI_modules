//! CPU classical analyzers for the five F8 capabilities. No model, no download.

use serde_json::{Value, json};

use crate::error::CameraAiError;
use crate::input::{Observation, Sample};

/// Horizontal FOV in degrees from focal length and sensor width.
pub fn horizontal_fov_deg(focal_mm: f64, sensor_width_mm: f64) -> Option<f64> {
    if !(focal_mm.is_finite() && sensor_width_mm.is_finite()) || focal_mm <= 0.0 || sensor_width_mm <= 0.0 {
        return None;
    }
    Some(2.0 * (sensor_width_mm / (2.0 * focal_mm)).atan().to_degrees())
}

fn last_first(samples: &[Sample]) -> Option<(&Sample, &Sample)> {
    Some((samples.first()?, samples.last()?))
}

fn dist(a: &Sample, b: &Sample) -> f64 {
    let dx = b.x_m - a.x_m;
    let dy = b.y_m - a.y_m;
    let dz = b.z_m - a.z_m;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Motion class ids (stable, language-independent).
pub fn classify_motion(obs: &Observation) -> Result<Value, CameraAiError> {
    if obs.samples.len() < 2 {
        return Ok(json!({
            "class": "unknown",
            "moving": false,
            "reason": "need at least two samples"
        }));
    }
    let (first, last) = last_first(&obs.samples).ok_or(CameraAiError::Field("samples"))?;
    let dyaw = (last.yaw_deg - first.yaw_deg).abs();
    let dpitch = (last.pitch_deg - first.pitch_deg).abs();
    let droll = (last.roll_deg - first.roll_deg).abs();
    let travel = dist(first, last);
    let dfocal = match (first.focal_mm.or(obs.lens.focal_mm), last.focal_mm.or(obs.lens.focal_mm)) {
        (Some(a), Some(b)) => (b - a).abs(),
        _ => 0.0,
    };
    let subject_locked = match (first.subject_x, first.subject_y, last.subject_x, last.subject_y) {
        (Some(x0), Some(y0), Some(x1), Some(y1)) => (x1 - x0).abs() < 0.08 && (y1 - y0).abs() < 0.08 && (x1 - 0.5).abs() < 0.2,
        _ => false,
    };
    let rotation = dyaw.max(dpitch).max(droll);
    let moving = travel > 0.05 || rotation > 1.0 || dfocal > 1.0;
    let class = if !moving {
        "static"
    } else if dfocal > 1.0 && dfocal >= rotation && travel < 0.15 {
        "zoom"
    } else if dyaw >= dpitch && dyaw >= droll && dyaw > 1.0 && travel < 0.2 {
        "pan"
    } else if dpitch > dyaw && dpitch > 1.0 && travel < 0.2 {
        "tilt"
    } else if travel > 0.05 && subject_locked {
        "tracking"
    } else if travel > 0.05 && rotation < 3.0 {
        "dolly"
    } else {
        "moving"
    };
    Ok(json!({
        "class": class,
        "moving": moving,
        "travelM": travel,
        "deltaYawDeg": dyaw,
        "deltaPitchDeg": dpitch,
        "deltaFocalMm": dfocal,
        "subjectLocked": subject_locked
    }))
}

/// Lens intelligence from metadata. Missing fields stay missing.
pub fn classify_lens(obs: &Observation) -> Result<Value, CameraAiError> {
    let focal = obs.lens.focal_mm.or_else(|| obs.samples.iter().rev().find_map(|s| s.focal_mm));
    let sensor_w = obs.lens.sensor_width_mm;
    let fov = match (focal, sensor_w) {
        (Some(f), Some(w)) => horizontal_fov_deg(f, w),
        _ => None,
    };
    let kind = match fov {
        Some(v) if v >= 70.0 => "wide",
        Some(v) if v >= 35.0 => "normal",
        Some(_) => "tele",
        None => "unknown",
    };
    Ok(json!({
        "focalMm": focal,
        "sensorWidthMm": sensor_w,
        "sensorHeightMm": obs.lens.sensor_height_mm,
        "horizontalFovDeg": fov,
        "kind": kind,
        "distortionK1": obs.lens.distortion_k1,
        "missingFocal": focal.is_none(),
        "missingSensor": sensor_w.is_none()
    }))
}

fn pose_of(obs: &Observation) -> (f64, f64, f64, f64, f64, f64, Option<f64>) {
    if let Some(s) = obs.samples.last() {
        (s.x_m, s.y_m, s.z_m, s.yaw_deg, s.pitch_deg, s.roll_deg, s.focal_mm.or(obs.lens.focal_mm))
    } else {
        (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, obs.lens.focal_mm)
    }
}

/// Virtual camera matching against `observation.reference`.
pub fn match_virtual(obs: &Observation) -> Result<Value, CameraAiError> {
    let Some(reference) = obs.reference.as_deref() else {
        return Ok(json!({
            "matched": false,
            "reason": "no reference camera"
        }));
    };
    let (x, y, z, yaw, pitch, roll, focal) = pose_of(obs);
    let (rx, ry, rz, ryaw, rpitch, rroll, rfocal) = pose_of(reference);
    let dx = rx - x;
    let dy = ry - y;
    let dz = rz - z;
    let pos = (dx * dx + dy * dy + dz * dz).sqrt();
    let dang = (ryaw - yaw).abs() + (rpitch - pitch).abs() + (rroll - roll).abs();
    let dfocal = match (focal, rfocal) {
        (Some(a), Some(b)) => (b - a).abs(),
        _ => 0.0,
    };
    let matched = pos < 0.05 && dang < 1.0 && dfocal < 1.0;
    Ok(json!({
        "matched": matched,
        "deltaXM": dx,
        "deltaYM": dy,
        "deltaZM": dz,
        "deltaYawDeg": ryaw - yaw,
        "deltaPitchDeg": rpitch - pitch,
        "deltaRollDeg": rroll - roll,
        "deltaFocalMm": rfocal.unwrap_or(0.0) - focal.unwrap_or(0.0),
        "positionErrorM": pos
    }))
}

/// Camera-to-scene intelligence: horizon, framing, headroom.
pub fn classify_scene(obs: &Observation) -> Result<Value, CameraAiError> {
    let roll = obs.samples.last().map(|s| s.roll_deg).unwrap_or(0.0);
    let subject_x = obs.samples.last().and_then(|s| s.subject_x);
    let subject_y = obs.samples.last().and_then(|s| s.subject_y);
    let horizon = if roll.abs() < 1.5 { "level" } else { "tilted" };
    let framing = match subject_x {
        Some(x) if (x - 0.33).abs() < 0.08 || (x - 0.67).abs() < 0.08 => "thirds",
        Some(x) if (x - 0.5).abs() < 0.1 => "centered",
        Some(_) => "off_center",
        None => "unknown",
    };
    let headroom = match subject_y {
        Some(y) if y < 0.25 => "tight",
        Some(y) if y > 0.55 => "low_in_frame",
        Some(_) => "ok",
        None => "unknown",
    };
    Ok(json!({
        "horizon": horizon,
        "rollDeg": roll,
        "framing": framing,
        "headroom": headroom,
        "subjectX": subject_x,
        "subjectY": subject_y
    }))
}

/// Production intelligence: shot size, coverage, continuity.
pub fn classify_production(obs: &Observation) -> Result<Value, CameraAiError> {
    let lens = classify_lens(obs)?;
    let fov = lens.get("horizontalFovDeg").and_then(Value::as_f64);
    let subject_h = obs.samples.last().and_then(|s| s.subject_h);
    let shot = match (fov, subject_h) {
        (_, Some(h)) if h >= 0.7 => "close_up",
        (_, Some(h)) if h >= 0.4 => "medium",
        (_, Some(_)) => "wide_shot",
        (Some(v), None) if v < 30.0 => "close_up",
        (Some(v), None) if v < 55.0 => "medium",
        (Some(_), None) => "wide_shot",
        _ => "unknown",
    };
    let motion = classify_motion(obs)?;
    let coverage = if obs.samples.len() < 2 { "insufficient" } else { "single_setup" };
    let direction = match (obs.samples.first().and_then(|s| s.subject_x), obs.samples.last().and_then(|s| s.subject_x)) {
        (Some(a), Some(b)) if b - a > 0.05 => "left_to_right",
        (Some(a), Some(b)) if a - b > 0.05 => "right_to_left",
        (Some(_), Some(_)) => "held",
        _ => "unknown",
    };
    Ok(json!({
        "shotSize": shot,
        "coverage": coverage,
        "screenDirection": direction,
        "motionClass": motion.get("class").cloned().unwrap_or(Value::Null)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Observation;

    fn obs(json: &str) -> Observation {
        Observation::parse_json(json).unwrap()
    }

    #[test]
    fn static_and_pan_and_zoom_are_classified() {
        let still = obs(r#"{"cameraId":"a","samples":[{"tick":0,"yawDeg":0},{"tick":1,"yawDeg":0.2}]}"#);
        assert_eq!(classify_motion(&still).unwrap()["class"], "static");
        let pan = obs(r#"{"cameraId":"a","samples":[{"tick":0,"yawDeg":0},{"tick":1,"yawDeg":12}]}"#);
        assert_eq!(classify_motion(&pan).unwrap()["class"], "pan");
        let zoom = obs(r#"{"cameraId":"a","lens":{"focalMm":35},"samples":[{"tick":0,"focalMm":35},{"tick":1,"focalMm":70}]}"#);
        assert_eq!(classify_motion(&zoom).unwrap()["class"], "zoom");
        let tilt = obs(r#"{"cameraId":"a","samples":[{"tick":0,"pitchDeg":0},{"tick":1,"pitchDeg":9}]}"#);
        assert_eq!(classify_motion(&tilt).unwrap()["class"], "tilt");
        let dolly = obs(r#"{"cameraId":"a","samples":[{"tick":0,"zM":0},{"tick":1,"zM":1.2}]}"#);
        assert_eq!(classify_motion(&dolly).unwrap()["class"], "dolly");
        let track = obs(r#"{"cameraId":"a","samples":[{"tick":0,"xM":0,"subjectX":0.5,"subjectY":0.4},{"tick":1,"xM":1.0,"subjectX":0.51,"subjectY":0.41}]}"#);
        assert_eq!(classify_motion(&track).unwrap()["class"], "tracking");
    }

    #[test]
    fn lens_fov_and_missing_metadata() {
        let known = obs(r#"{"cameraId":"a","lens":{"focalMm":50,"sensorWidthMm":36}}"#);
        let v = classify_lens(&known).unwrap();
        assert_eq!(v["kind"], "normal");
        assert!(v["horizontalFovDeg"].as_f64().unwrap() > 30.0);
        let missing = obs(r#"{"cameraId":"a"}"#);
        assert_eq!(classify_lens(&missing).unwrap()["kind"], "unknown");
        assert_eq!(classify_lens(&missing).unwrap()["missingFocal"], true);
    }
}
