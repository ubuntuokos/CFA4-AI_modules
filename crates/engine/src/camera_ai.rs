//! Camera AI Intelligence commands (F8). Analysis only suggests. Approval is human-only.

use cfa4_camera_ai::{AnalyzeOptions, Capability, HumanGesture, Observation, Store, job_spec, suggest};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::{EngineError, Result, Session};

/// Commands only a person may run (R5.12).
pub const HUMAN_ONLY: &[&str] = &["cameraAi.approve", "cameraAi.reject"];

fn err(cmd: &str, e: impl std::fmt::Display) -> EngineError {
    bad(cmd, e.to_string())
}

fn observation_of(cmd: &str, p: &Value) -> Result<Observation> {
    let raw = p.get("observation").ok_or_else(|| bad(cmd, "missing `observation`"))?;
    let text = serde_json::to_string(raw).map_err(|e| bad(cmd, e.to_string()))?;
    Observation::parse_json(&text).map_err(|e| err(cmd, e))
}

fn options_of(p: &Value) -> AnalyzeOptions {
    AnalyzeOptions {
        ai_enabled: p.get("aiEnabled").and_then(Value::as_bool).unwrap_or(false),
        model_ready: p.get("modelReady").and_then(Value::as_bool).unwrap_or(false),
        gpu_available: p.get("gpuAvailable").and_then(Value::as_bool).unwrap_or(false),
        license_accepted: p.get("licenseAccepted").and_then(Value::as_bool).unwrap_or(false),
        license_unknown: p.get("licenseUnknown").and_then(Value::as_bool).unwrap_or(false),
        model_output: p.get("modelOutput").cloned(),
        language: str_p(p, "language").map(str::to_string),
    }
}

fn capabilities(_s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({
        "capabilities": Capability::all().iter().map(|c| c.id()).collect::<Vec<_>>(),
        "cpuFallback": false,
        "downloadsModels": cfa4_camera_ai::DOWNLOADS_MODELS,
        "languageIndependent": cfa4_camera_ai::LANGUAGE_INDEPENDENT,
        "languages": cfa4_camera_ai::SUPPORTED_LANGUAGES,
        "aiRequiresModelAndGpu": true,
        "unknownLicense": "needs_acceptance",
    }))
}

fn analyze(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "cameraAi.analyze";
    let cap_id = str_p(p, "capability").ok_or_else(|| bad(C, "missing `capability`"))?;
    let cap = Capability::parse(cap_id).map_err(|e| err(C, e))?;
    let obs = observation_of(C, p)?;
    let opts = options_of(p);
    let id = str_p(p, "suggestionId").unwrap_or("sug-1");
    let suggestion = suggest(cap, &obs, &opts, id).map_err(|e| err(C, e))?;
    let task = cfa4_ai_jobs::AiJobSpec::make_task_id("ai-job", "0190a000-0000-7000-8000-000000000001", 1).map_err(|e| err(C, e))?;
    let spec = job_spec(cap, &task, &opts).map_err(|e| err(C, e))?;
    s.camera_ai.insert_pending(suggestion.clone()).map_err(|e| err(C, e))?;
    Ok(json!({
        "suggestion": suggestion,
        "job": spec,
        "approvedUnchanged": true
    }))
}

fn preview(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "cameraAi.preview";
    let id = str_p(p, "suggestionId").ok_or_else(|| bad(C, "missing `suggestionId`"))?;
    let suggestion = s.camera_ai.suggestion(id).ok_or_else(|| bad(C, format!("suggestion `{id}` was not found")))?;
    Ok(json!({
        "preview": suggestion.preview,
        "rationale": suggestion.rationale,
        "status": suggestion.status,
        "path": suggestion.path
    }))
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({
        "pending": s.camera_ai.pending(),
        "approved": s.camera_ai.approved()
    }))
}

fn approval_log(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({ "entries": s.camera_ai.log(), "audit": s.camera_ai.audit_events() }))
}

fn approve(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "cameraAi.approve";
    if !s.human_gesture {
        return Err(EngineError::HumanOnly(C.into()));
    }
    let id = str_p(p, "suggestionId").ok_or_else(|| bad(C, "missing `suggestionId`"))?;
    let utc_ms = p.get("utcMs").and_then(Value::as_i64).unwrap_or(0);
    let suggestion = s.camera_ai.approve(HumanGesture::from_engine(), id, utc_ms).map_err(|e| err(C, e))?;
    Ok(json!({ "suggestion": suggestion, "log": s.camera_ai.log() }))
}

fn reject(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "cameraAi.reject";
    if !s.human_gesture {
        return Err(EngineError::HumanOnly(C.into()));
    }
    let id = str_p(p, "suggestionId").ok_or_else(|| bad(C, "missing `suggestionId`"))?;
    let utc_ms = p.get("utcMs").and_then(Value::as_i64).unwrap_or(0);
    let suggestion = s.camera_ai.reject(HumanGesture::from_engine(), id, utc_ms).map_err(|e| err(C, e))?;
    Ok(json!({ "suggestion": suggestion, "log": s.camera_ai.log() }))
}

fn overwrite_attempt(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "cameraAi.overwriteApproved";
    let camera = str_p(p, "cameraId").unwrap_or("");
    let cap = str_p(p, "capability").unwrap_or("");
    let preview = p.get("preview").cloned().unwrap_or(Value::Null);
    match s.camera_ai.overwrite_approved(camera, cap, preview) {
        Ok(()) => Err(bad(C, "overwrite unexpectedly succeeded")),
        Err(e) => Err(err(C, e)),
    }
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    let w = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: true };
    vec![
        q("cameraAi.capabilities", "Camera AI Capabilities", "{}", capabilities),
        q(
            "cameraAi.analyze",
            "Analyze Camera AI",
            r#"{"capability":str,"observation":object,"suggestionId":str?,"aiEnabled":bool?,"modelReady":bool?,"gpuAvailable":bool?,"licenseAccepted":bool?,"licenseUnknown":bool?,"modelOutput":object?,"language":str?}"#,
            analyze,
        ),
        q("cameraAi.preview", "Camera AI Preview", r#"{"suggestionId":str}"#, preview),
        q("cameraAi.list", "Camera AI Suggestions", "{}", list),
        q("cameraAi.approvalLog", "Camera AI Approval Log", "{}", approval_log),
        w("cameraAi.approve", "Approve Camera AI Suggestion", r#"{"suggestionId":str,"utcMs":int?}"#, approve),
        w("cameraAi.reject", "Reject Camera AI Suggestion", r#"{"suggestionId":str,"utcMs":int?}"#, reject),
        q("cameraAi.overwriteApproved", "Overwrite Approved Camera AI Data", r#"{"cameraId":str?,"capability":str?,"preview":object?}"#, overwrite_attempt),
    ]
}

/// Session store alias so `Session` can name the type.
pub type CameraAiSession = Store;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use serde_json::json;

    fn observation() -> Value {
        json!({
            "cameraId": "cam-a",
            "lens": {"focalMm": 35.0, "sensorWidthMm": 36.0},
            "samples": [
                {"tick": 0, "yawDeg": 0.0},
                {"tick": 10, "yawDeg": 12.0}
            ]
        })
    }

    #[test]
    fn analyze_works_without_ai_and_execute_cannot_approve() {
        let mut s = Session::default();
        let caps = s.execute("cameraAi.capabilities", json!({})).unwrap();
        assert_eq!(caps["downloadsModels"], json!(false));
        assert_eq!(caps["cpuFallback"], json!(false));
        let out = s
            .execute("cameraAi.analyze", json!({"capability": "camera.motion", "observation": observation(), "suggestionId": "s1", "aiEnabled": false}))
            .unwrap();
        assert_eq!(out["suggestion"]["status"], json!("PENDING_REVIEW"));
        assert!(out["suggestion"]["preview"]["class"].is_string());
        assert!(out["suggestion"]["rationale"].as_str().is_some_and(|t| !t.is_empty()));
        let refused = s.execute("cameraAi.approve", json!({"suggestionId": "s1"})).unwrap_err();
        assert!(matches!(refused, EngineError::HumanOnly(_)));
        assert!(s.camera_ai.approved().is_empty());
        let approved = s.execute_human("cameraAi.approve", json!({"suggestionId": "s1", "utcMs": 10})).unwrap();
        assert_eq!(approved["suggestion"]["status"], json!("APPROVED"));
        assert_eq!(s.camera_ai.log().len(), 1);
        let overwrite = s.execute("cameraAi.overwriteApproved", json!({"cameraId": "cam-a", "capability": "camera.motion"})).unwrap_err();
        assert!(overwrite.to_string().contains("CAMAI_APPROVED_LOCKED") || overwrite.to_string().contains("cannot be overwritten"));
        let again = s.execute("cameraAi.analyze", json!({"capability": "camera.motion", "observation": observation(), "suggestionId": "s2"}));
        assert!(again.is_err());
        assert_eq!(s.camera_ai.approved()[0].id, "s1");
    }

    #[test]
    fn ai_enabled_without_model_blocks_and_does_not_fall_back_to_cpu() {
        let mut s = Session::default();
        let err = s
            .execute(
                "cameraAi.analyze",
                json!({
                    "capability": "camera.lens",
                    "observation": observation(),
                    "suggestionId": "lens-1",
                    "aiEnabled": true,
                    "modelReady": false,
                    "gpuAvailable": true
                }),
            )
            .unwrap_err();
        assert!(err.to_string().contains("unavailable") || err.to_string().contains("CAMAI_UNAVAILABLE"));
        assert!(s.camera_ai.pending().is_empty());
    }

    #[test]
    fn ai_enabled_without_gpu_is_cpu_prohibited() {
        let mut s = Session::default();
        let err = s
            .execute(
                "cameraAi.analyze",
                json!({
                    "capability": "camera.lens",
                    "observation": observation(),
                    "suggestionId": "lens-2",
                    "aiEnabled": true,
                    "modelReady": true,
                    "gpuAvailable": false,
                    "licenseAccepted": true,
                    "modelOutput": {"kind": "normal"}
                }),
            )
            .unwrap_err();
        assert!(err.to_string().contains("AIJOB_CPU_PROHIBITED"));
    }

    #[test]
    fn unknown_license_needs_acceptance_and_is_not_prohibited() {
        let mut s = Session::default();
        let err = s
            .execute(
                "cameraAi.analyze",
                json!({
                    "capability": "camera.lens",
                    "observation": observation(),
                    "suggestionId": "lens-3",
                    "aiEnabled": true,
                    "modelReady": true,
                    "gpuAvailable": true,
                    "licenseUnknown": true,
                    "licenseAccepted": false,
                    "modelOutput": {"kind": "normal"}
                }),
            )
            .unwrap_err();
        let text = err.to_string();
        assert!(text.contains("NeedsAcceptance"));
        assert!(!text.contains("AIJOB_CPU_PROHIBITED"));
        assert!(!text.to_ascii_lowercase().contains("prohibit"));
    }

    #[test]
    fn camera_ai_approval_does_not_write_project_data() {
        let mut s = Session::default();
        s.execute("cameraAi.analyze", json!({"capability": "camera.motion", "observation": observation(), "suggestionId": "s1"})).unwrap();
        let before = s.project.clone();
        let revision = s.revision;
        s.execute_human("cameraAi.approve", json!({"suggestionId": "s1", "utcMs": 10})).unwrap();
        assert_eq!(*s.project, *before);
        assert_eq!(s.revision, revision);
        let dir = std::env::temp_dir().join(format!("cfa4-camai-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("camai.fcproj");
        s.execute("file.saveAs", json!({"path": path.to_string_lossy()})).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("cameraAi"));
        assert!(!saved.contains("camera.motion"));
        assert!(!saved.contains("PENDING_REVIEW"));
        std::fs::remove_dir_all(dir).ok();
    }
}
