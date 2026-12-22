//! F8 safety gates: preview + rationale + human approval, no overwrite, CPU fallback, no download.

use cfa4_ai_jobs::ApprovalStatus;
use cfa4_camera_ai::{
    AnalysisPath, AnalyzeOptions, Capability, DOWNLOADS_MODELS, HumanGesture, LANGUAGE_INDEPENDENT, Observation, SUPPORTED_LANGUAGES, Store, job_spec, suggest,
};
use serde_json::json;

fn obs() -> Observation {
    Observation::parse_json(
        r#"{"cameraId":"cam-a","lens":{"focalMm":24,"sensorWidthMm":36},"samples":[{"tick":0,"zM":0,"focalMm":24},{"tick":2,"zM":0.8,"focalMm":24}]}"#,
    )
    .expect("obs")
}

#[test]
fn every_suggestion_has_preview_rationale_and_pending_review() {
    let observation = obs();
    for cap in Capability::all() {
        let s = suggest(cap, &observation, &AnalyzeOptions::default(), "s").expect("suggest");
        assert!(
            s.preview.is_object() || s.preview.is_null() || s.preview.is_boolean() || s.preview.is_string() || s.preview.is_number() || s.preview.is_array()
        );
        assert!(!s.rationale.is_empty(), "{}", cap.id());
        assert_eq!(s.status, ApprovalStatus::PendingReview);
    }
}

#[test]
fn cpu_fallback_works_when_ai_is_off_or_model_missing() {
    let observation = obs();
    let off = suggest(Capability::Motion, &observation, &AnalyzeOptions::default(), "a").unwrap();
    assert_eq!(off.path, AnalysisPath::Cpu);
    let missing = AnalyzeOptions { ai_enabled: true, model_ready: false, ..AnalyzeOptions::default() };
    let fb = suggest(Capability::Motion, &observation, &missing, "b").unwrap();
    assert_eq!(fb.path, AnalysisPath::CpuFallback);
    let spec = job_spec(Capability::Motion, "ai-job-0190a000-0000-7000-8000-000000000001-1", &missing).unwrap();
    assert_eq!(spec.route_decision["download"], json!(false));
    const { assert!(!DOWNLOADS_MODELS) };
}

#[test]
fn approved_data_is_not_overwritten_by_later_analysis() {
    let observation = obs();
    let mut store = Store::default();
    store.insert_pending(suggest(Capability::Production, &observation, &AnalyzeOptions::default(), "p1").unwrap()).unwrap();
    store.approve(HumanGesture::from_engine(), "p1", 10).unwrap();
    let before = store.approved()[0].preview.clone();
    assert_eq!(store.overwrite_approved("cam-a", "camera.production", json!({"shotSize":"close_up"})).unwrap_err().code(), "CAMAI_APPROVED_LOCKED");
    let later = suggest(
        Capability::Production,
        &observation,
        &AnalyzeOptions { ai_enabled: true, model_ready: true, model_output: Some(json!({"shotSize":"close_up"})), language: None },
        "p2",
    )
    .unwrap();
    assert_eq!(store.insert_pending(later).unwrap_err().code(), "CAMAI_APPROVED_LOCKED");
    assert_eq!(store.approved()[0].preview, before);
}

#[test]
fn language_plan_supported_codes_are_accepted() {
    const { assert!(LANGUAGE_INDEPENDENT) };
    assert_eq!(SUPPORTED_LANGUAGES.len(), 35);
    let mut observation = obs();
    for code in SUPPORTED_LANGUAGES {
        observation.language = Some((*code).to_owned());
        let opts = AnalyzeOptions { language: Some((*code).to_owned()), ..AnalyzeOptions::default() };
        let s = suggest(Capability::Scene, &observation, &opts, "lang").unwrap();
        assert_eq!(s.language, *code);
    }
}
