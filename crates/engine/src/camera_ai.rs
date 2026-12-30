//! Camera AI Intelligence commands (F8). Analysis only suggests. Approval is human-only.

use std::path::Path;

use cfa4_ai_model_registry::route::canonical_capability;
use cfa4_ai_models::{LicenseText, Scope, Sha256Hex, StoreLocation, acceptance::Acceptance};
use cfa4_camera_ai::{AnalyzeOptions, Capability, HumanGesture, Observation, Store, job_spec, suggest};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::models::InstalledModel;
use crate::{EngineError, Result, Session};

/// Commands only a person may run (R5.12).
pub const HUMAN_ONLY: &[&str] = &["cameraAi.approve", "cameraAi.reject", "cameraAi.acceptLicense"];

/// What the existing model manager, worker manifests and GPU probe know for one capability.
#[derive(Clone, Debug, Default)]
struct RuntimeFacts {
    model_ready: bool,
    model_id: Option<String>,
    weight_sha256: Option<String>,
    model_source: &'static str,
    gpu_available: bool,
    license_determined: bool,
    license_unknown: bool,
    license_accepted: bool,
    license_text: Option<String>,
    missing: Vec<&'static str>,
}

fn err(cmd: &str, e: impl std::fmt::Display) -> EngineError {
    bad(cmd, e.to_string())
}

fn observation_of(cmd: &str, p: &Value) -> Result<Observation> {
    let raw = p.get("observation").ok_or_else(|| bad(cmd, "missing `observation`"))?;
    let text = serde_json::to_string(raw).map_err(|e| bad(cmd, e.to_string()))?;
    Observation::parse_json(&text).map_err(|e| err(cmd, e))
}

fn gpu_available() -> bool {
    cfa4_route::probe::probe(Path::new("/")).gpus().next().is_some()
}

fn store_location(root: &str) -> Option<StoreLocation> {
    serde_json::from_value(json!({ "root": root })).ok().filter(|_| Path::new(root).is_absolute())
}

fn store_has(s: &Session, hash: &str) -> bool {
    let Ok(parsed) = Sha256Hex::parse(hash) else {
        return false;
    };
    s.prefs.model_stores.iter().filter_map(|root| store_location(root)).any(|loc| loc.store_path(&parsed).is_file())
}

fn accepted_hash(s: &Session, model: &str, hash: &str) -> bool {
    s.prefs.model_acceptances.iter().any(|(m, h, scope, _)| m == model && h == hash && *scope == Scope::Everywhere)
}

fn license_needs_acceptance(text: &str) -> Option<bool> {
    LicenseText::new(text).ok().map(|t| t.needs_warning())
}

fn json_license(license: &impl serde::Serialize) -> Option<String> {
    let value = serde_json::to_value(license).ok()?;
    let obj = value.as_object()?;
    for key in ["weights", "model", "spdx", "id", "name"] {
        if let Some(text) = obj.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            return Some(text.to_owned());
        }
    }
    None
}

fn weight_hash_of(weights: &[impl serde::Serialize]) -> Option<String> {
    weights.iter().find_map(|w| serde_json::to_value(w).ok()?.get("sha256")?.as_str().map(str::to_owned))
}

fn capability_matches(want: &str, got: &str) -> bool {
    want == got || canonical_capability(want) == got || want == canonical_capability(got)
}

fn journal_model(s: &Session, capability: &str) -> Option<InstalledModel> {
    let journal = s.model_journal.as_ref()?;
    let models = journal.for_capability(capability).ok()?;
    let chosen = s.prefs.model_choices.get(capability);
    if let Some(choice) = chosen
        && let Some(found) = models.iter().find(|m| m.id == choice.model && m.revision == choice.revision && m.state == "installed")
    {
        return Some(found.clone());
    }
    // CFA4 never picks a restricted model on its own
    models.into_iter().find(|m| m.state == "installed" && !crate::models_behaviour::needs_choice(s, &m.id, &m.revision))
}

fn facts_of(s: &Session, capability: &str) -> RuntimeFacts {
    let mut facts = RuntimeFacts { gpu_available: gpu_available(), model_source: "none", ..RuntimeFacts::default() };
    if let Some(model) = journal_model(s, capability) {
        facts.model_ready = true;
        facts.model_source = "journal";
        facts.model_id = Some(model.id.clone());
        facts.weight_sha256 = model.files.first().map(|f| f.sha256.clone());
        facts.missing.push("journal InstalledModel has no licence field");
    }
    if !facts.model_ready {
        let set = crate::models_catalog::manifests(s);
        if let Some(installed) = set.installed.iter().find(|m| capability_matches(capability, &m.manifest.capability.id)) {
            let hash = weight_hash_of(&installed.manifest.weights);
            let ready = hash.as_deref().is_some_and(|h| store_has(s, h));
            if ready {
                facts.model_ready = true;
                facts.model_source = "manifest";
                facts.model_id = Some(installed.manifest.capability.implementation.clone());
                facts.weight_sha256 = hash;
                match json_license(&installed.manifest.license) {
                    Some(text) => {
                        facts.license_text = Some(text.clone());
                        if let Some(needs) = license_needs_acceptance(&text) {
                            facts.license_determined = true;
                            facts.license_unknown = needs;
                        } else {
                            facts.missing.push("worker manifest licence text is not usable");
                        }
                    }
                    None => {
                        facts.license_determined = true;
                        facts.license_unknown = true;
                        facts.license_text = Some("unknown".into());
                    }
                }
            }
        }
    }
    if facts.model_ready && !facts.license_determined {
        // A present model whose licence cannot be read is the unknown-licence case: warn, do not invent MIT.
        facts.license_unknown = true;
    }
    if let (Some(id), Some(hash)) = (facts.model_id.as_deref(), facts.weight_sha256.as_deref()) {
        facts.license_accepted = accepted_hash(s, id, hash);
    }
    if !facts.model_ready {
        facts.missing.push("no installed camera model for this capability in the journal or worker manifests");
    }
    facts
}

fn flag(p: &Value, key: &str, fallback: bool) -> bool {
    p.get(key).and_then(Value::as_bool).unwrap_or(fallback)
}

fn options_of(s: &Session, p: &Value, capability: &str) -> AnalyzeOptions {
    let facts = facts_of(s, capability);
    AnalyzeOptions {
        ai_enabled: flag(p, "aiEnabled", false),
        model_ready: flag(p, "modelReady", facts.model_ready),
        gpu_available: flag(p, "gpuAvailable", facts.gpu_available),
        license_accepted: flag(p, "licenseAccepted", facts.license_accepted),
        license_unknown: flag(p, "licenseUnknown", facts.license_unknown),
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

fn status(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "cameraAi.status";
    let cap_id = str_p(p, "capability").ok_or_else(|| bad(C, "missing `capability`"))?;
    Capability::parse(cap_id).map_err(|e| err(C, e))?;
    let facts = facts_of(s, cap_id);
    let needs = facts.model_ready && facts.license_unknown && !facts.license_accepted;
    Ok(json!({
        "capability": cap_id,
        "modelReady": facts.model_ready,
        "modelId": facts.model_id,
        "weightSha256": facts.weight_sha256,
        "modelSource": facts.model_source,
        "gpuAvailable": facts.gpu_available,
        "gpuSource": "cfa4-route probe",
        "licenseDetermined": facts.license_determined,
        "licenseUnknown": facts.license_unknown,
        "licenseAccepted": facts.license_accepted,
        "license": facts.license_text,
        "needsAcceptance": needs,
        "downloadsModels": false,
        "missing": facts.missing,
    }))
}

fn accept_license(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "cameraAi.acceptLicense";
    if !s.human_gesture {
        return Err(EngineError::HumanOnly(C.into()));
    }
    let cap_id = str_p(p, "capability").ok_or_else(|| bad(C, "missing `capability`"))?;
    Capability::parse(cap_id).map_err(|e| err(C, e))?;
    let facts = facts_of(s, cap_id);
    if !facts.model_ready {
        return Err(bad(C, "no local camera model is ready: there is nothing to accept"));
    }
    if !facts.license_unknown {
        return Err(bad(C, "the licence has no warning: there is nothing to accept"));
    }
    let (Some(model), Some(hash)) = (facts.model_id, facts.weight_sha256) else {
        return Err(bad(C, "the ready model has no id or weights hash: the acceptance cannot be recorded"));
    };
    if facts.license_accepted {
        return Ok(json!({"capability": cap_id, "accepted": true, "already": true}));
    }
    let mut prefs = s.prefs.clone();
    let warning = facts.license_text.unwrap_or_else(|| "unknown".into());
    if !prefs.model_acceptances.restore(
        &model,
        &hash,
        Scope::Everywhere,
        Acceptance { accepted_at: unix_now(), warning: format!("camera AI unclear terms accepted by the user: {warning}") },
    ) && !accepted_hash(s, &model, &hash)
    {
        return Err(bad(C, "the acceptance could not be recorded"));
    }
    s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    Ok(json!({"capability": cap_id, "model": model, "accepted": true}))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs()).unwrap_or(0)
}

fn analyze(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "cameraAi.analyze";
    let cap_id = str_p(p, "capability").ok_or_else(|| bad(C, "missing `capability`"))?;
    let cap = Capability::parse(cap_id).map_err(|e| err(C, e))?;
    let obs = observation_of(C, p)?;
    let opts = options_of(s, p, cap_id);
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
        q("cameraAi.status", "Camera AI Runtime Status", r#"{"capability":str}"#, status),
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
        w("cameraAi.acceptLicense", "Accept Camera AI Model Licence", r#"{"capability":str}"#, accept_license),
        q("cameraAi.overwriteApproved", "Overwrite Approved Camera AI Data", r#"{"cameraId":str?,"capability":str?,"preview":object?}"#, overwrite_attempt),
    ]
}

/// Session store alias so `Session` can name the type.
pub type CameraAiSession = Store;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use crate::models::{InstalledFile, InstalledModel, ModelJournal, SavedAcceptance};
    use serde_json::json;
    use std::sync::Arc;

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

    struct CameraDb;

    impl ModelJournal for CameraDb {
        fn store_chosen(&self, _: &str) {}
        fn accepted(&self, _: &SavedAcceptance) {}
        fn imported(&self, _: &cfa4_ai_models::ModelRecord, _: &str) {}
        fn moved(&self, _: &str, _: &str, _: &str) {}
        fn list(&self) -> std::result::Result<Vec<InstalledModel>, String> {
            self.for_capability("camera.lens")
        }
        fn for_capability(&self, capability: &str) -> std::result::Result<Vec<InstalledModel>, String> {
            if capability == "camera.lens" {
                Ok(vec![InstalledModel {
                    id: "local/camera-lens".into(),
                    family: "camera".into(),
                    revision: "v1".into(),
                    state: "installed".into(),
                    files: vec![InstalledFile {
                        sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
                        file_name: "lens.onnx".into(),
                        size_bytes: 1,
                        stores: Vec::new(),
                    }],
                }])
            } else {
                Ok(Vec::new())
            }
        }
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
    fn omitted_flags_use_existing_sources_and_block_when_no_camera_model() {
        let mut s = Session::default();
        let st = s.execute("cameraAi.status", json!({"capability": "camera.lens"})).unwrap();
        assert_eq!(st["modelReady"], json!(false));
        assert_eq!(st["downloadsModels"], json!(false));
        assert_eq!(st["gpuAvailable"], json!(gpu_available()));
        let err = s
            .execute(
                "cameraAi.analyze",
                json!({
                    "capability": "camera.lens",
                    "observation": observation(),
                    "suggestionId": "lens-omit",
                    "aiEnabled": true
                }),
            )
            .unwrap_err();
        assert!(err.to_string().contains("unavailable") || err.to_string().contains("CAMAI_UNAVAILABLE"));
    }

    #[test]
    fn journal_model_is_ready_and_unread_license_needs_acceptance() {
        let mut s = Session { model_journal: Some(Arc::new(CameraDb)), ..Session::default() };
        let st = s.execute("cameraAi.status", json!({"capability": "camera.lens"})).unwrap();
        assert_eq!(st["modelReady"], json!(true));
        assert_eq!(st["modelSource"], json!("journal"));
        assert_eq!(st["licenseDetermined"], json!(false));
        assert_eq!(st["needsAcceptance"], json!(true));
        let err = s
            .execute(
                "cameraAi.analyze",
                json!({
                    "capability": "camera.lens",
                    "observation": observation(),
                    "suggestionId": "lens-j",
                    "aiEnabled": true,
                    "gpuAvailable": true,
                    "modelOutput": {"kind": "normal"}
                }),
            )
            .unwrap_err();
        assert!(err.to_string().contains("NeedsAcceptance"));
        let refused = s.execute("cameraAi.acceptLicense", json!({"capability": "camera.lens"})).unwrap_err();
        assert!(matches!(refused, EngineError::HumanOnly(_)));
        s.execute_human("cameraAi.acceptLicense", json!({"capability": "camera.lens"})).unwrap();
        let out = s
            .execute(
                "cameraAi.analyze",
                json!({
                    "capability": "camera.lens",
                    "observation": observation(),
                    "suggestionId": "lens-j2",
                    "aiEnabled": true,
                    "gpuAvailable": true,
                    "modelOutput": {"kind": "normal"}
                }),
            )
            .unwrap();
        assert_eq!(out["suggestion"]["path"], json!("model"));
        assert!(out["suggestion"]["warnings"].as_array().is_some_and(|w| w.iter().any(|x| x.as_str().is_some_and(|t| t.contains("NeedsAcceptance")))));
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
    fn known_license_runs_without_extra_acceptance() {
        let mut s = Session::default();
        let out = s
            .execute(
                "cameraAi.analyze",
                json!({
                    "capability": "camera.lens",
                    "observation": observation(),
                    "suggestionId": "lens-known",
                    "aiEnabled": true,
                    "modelReady": true,
                    "gpuAvailable": true,
                    "licenseUnknown": false,
                    "licenseAccepted": false,
                    "modelOutput": {"kind": "normal"}
                }),
            )
            .unwrap();
        assert_eq!(out["suggestion"]["path"], json!("model"));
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
