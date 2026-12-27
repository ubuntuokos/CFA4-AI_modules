//! Camera AI Intelligence (CFA4-CAMERA-INTELLIGENCE-001 F8). Layer L2.
//!
//! Five capabilities suggest; they never overwrite approved data. Classical CPU analysis runs
//! only with AI disabled. With AI enabled, a missing model or GPU blocks. No model download.
//! Approval needs a human gesture.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod analyze;
pub mod error;
pub mod input;
pub mod job;
pub mod language;
pub mod store;
pub mod suggest;

pub use error::CameraAiError;
pub use input::{LensMeta, MAX_INPUT_BYTES, MAX_SAMPLES, Observation, Sample};
pub use job::{IMPL_CPU, IMPL_MODEL, job_spec};
pub use language::{LANGUAGE_INDEPENDENT, SUPPORTED_LANGUAGES, is_supported, resolve as resolve_language};
pub use store::{ApprovalLogEntry, HumanGesture, Store};
pub use suggest::{AnalysisPath, AnalyzeOptions, Capability, Suggestion, admit_route, allowed_backends, device_preference, suggest};

/// Crate-level contract: analysis never downloads weights.
pub const DOWNLOADS_MODELS: bool = false;

#[cfg(test)]
mod tests {
    use super::*;
    use cfa4_ai_jobs::ApprovalStatus;
    use serde_json::json;

    fn sample_obs() -> Observation {
        Observation::parse_json(
            r#"{"cameraId":"cam-a","language":"hu","lens":{"focalMm":35,"sensorWidthMm":36},"samples":[{"tick":0,"yawDeg":0,"subjectX":0.5,"subjectY":0.4,"subjectH":0.5},{"tick":254016000000,"yawDeg":10,"subjectX":0.51,"subjectY":0.4,"subjectH":0.5}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn analyze_without_ai_still_suggests_and_never_downloads() {
        const { assert!(!DOWNLOADS_MODELS) };
        let obs = sample_obs();
        let s = suggest(Capability::Motion, &obs, &AnalyzeOptions::default(), "sug-1").unwrap();
        assert_eq!(s.path, AnalysisPath::Cpu);
        assert_eq!(s.status, ApprovalStatus::PendingReview);
        assert_eq!(s.language, "hu");
        assert!(s.preview.get("class").is_some());
        assert!(!s.rationale.is_empty());
    }

    #[test]
    fn ai_never_overwrites_approved_data() {
        let obs = sample_obs();
        let mut store = Store::default();
        let first = suggest(Capability::Lens, &obs, &AnalyzeOptions::default(), "sug-1").unwrap();
        store.insert_pending(first).unwrap();
        let approved = store.approve(HumanGesture::from_engine(), "sug-1", 1_700_000_000_000).unwrap();
        assert_eq!(approved.status, ApprovalStatus::Approved);
        let locked = store.overwrite_approved("cam-a", "camera.lens", json!({"kind":"tele"}));
        assert_eq!(locked.unwrap_err().code(), "CAMAI_APPROVED_LOCKED");
        let again = suggest(Capability::Lens, &obs, &AnalyzeOptions::default(), "sug-2").unwrap();
        assert_eq!(store.insert_pending(again).unwrap_err().code(), "CAMAI_APPROVED_LOCKED");
        assert_eq!(store.approved().len(), 1);
        assert_eq!(store.approved()[0].id, "sug-1");
        assert_eq!(store.log().len(), 1);
        assert_eq!(store.log()[0].actor, "human");
        assert_eq!(store.log()[0].decision, "APPROVED");
        assert!(!store.audit_events().is_empty());
    }

    #[test]
    fn approval_without_pending_is_not_found() {
        let mut store = Store::default();
        let err = store.approve(HumanGesture::from_engine(), "missing", 0).unwrap_err();
        assert_eq!(err.code(), "CAMAI_NOT_FOUND");
    }
}
