use cfa4_ai_admission::{Decision, Shortfall};
use cfa4_ai_model_registry::manifest::parse;
use cfa4_ai_model_registry::route::{Candidate, Code};
use cfa4_workforce::{AdmissionDecision, EvidenceState, ModelEligibility};
use cfa4_workforce_ai::snapshots::{MAX_REASON_CHARS, admission_snapshot, evidence_state, platform_snapshot, route_snapshots};

fn candidate(code: Code, detail: &str) -> Candidate {
    Candidate {
        implementation: "align-wav2vec2".into(),
        version: "0.2.1".into(),
        code,
        detail: detail.into(),
        would_run: code == Code::Runnable,
        behaviour: None,
    }
}

#[test]
fn a_model_that_only_needs_acceptance_is_a_suggestion_not_executable() {
    let s = route_snapshots(&candidate(Code::ModelNeedsAcceptance, ""));
    assert_eq!(s.model, ModelEligibility::NeedsAcceptance { model_ref: "align-wav2vec2".into() });
    assert_eq!(s.admission, AdmissionDecision::Accept);
    assert_eq!(s.model_licence_needs_acceptance, Some(true));
}

#[test]
fn a_missing_or_blocked_model_is_ineligible_and_never_accepted() {
    for code in [Code::ModelMissing, Code::ModelBlocked] {
        let s = route_snapshots(&candidate(code, ""));
        assert!(matches!(s.model, ModelEligibility::Ineligible { .. }), "{code:?}");
        assert_ne!(s.admission, AdmissionDecision::Accept, "{code:?}");
    }
}

#[test]
fn waiting_and_approval_are_wait_not_reject() {
    for code in [Code::Waiting, Code::NeedsApproval, Code::NeedsApprovalAfterFailure] {
        assert!(matches!(route_snapshots(&candidate(code, "gpu busy")).admission, AdmissionDecision::Wait { .. }), "{code:?}");
    }
}

#[test]
fn machine_and_user_exclusions_are_rejected() {
    for code in [Code::Excluded, Code::OtherPinned, Code::LanguageNotCovered, Code::NoValidatedPath, Code::InvalidPaths, Code::DoesNotFit] {
        assert!(matches!(route_snapshots(&candidate(code, "x")).admission, AdmissionDecision::Reject { .. }), "{code:?}");
    }
}

#[test]
fn reasons_are_bounded_and_free_of_control_characters() {
    let long = format!("a\u{0}b\n{}", "x".repeat(10_000));
    let AdmissionDecision::Wait { reason } = route_snapshots(&candidate(Code::Waiting, &long)).admission else { panic!("expected Wait") };
    assert!(reason.chars().count() <= MAX_REASON_CHARS);
    assert!(!reason.chars().any(char::is_control));
}

#[test]
fn admission_decisions_map_without_touching_reservations() {
    let defer = Decision::Defer { reason: "vram".into(), shortfall: Shortfall { ram: 0, vram: 1, disk: 0 }, options: Vec::new(), warnings: Vec::new() };
    assert_eq!(admission_snapshot(&defer), AdmissionDecision::Wait { reason: "vram".into() });
}

#[test]
fn evidence_is_verified_only_by_a_passed_gate() {
    assert_eq!(evidence_state(None), EvidenceState::Pending);
    assert_eq!(evidence_state(Some(true)), EvidenceState::Verified);
    assert_eq!(evidence_state(Some(false)), EvidenceState::Failed);
}

fn worker(paths: &str) -> String {
    format!(
        "manifest_version = 5\n[capability]\nid = \"AU-037\"\nimpl = \"a\"\nversion = \"0.1.0\"\n[runtime]\nkind = \"onnx\"\n[io]\n[resources]\n[license]\n{paths}"
    )
}

#[test]
fn gpu_vendor_neutrality_needs_a_non_nvidia_path() {
    let cuda = "[[paths]]\nid = \"g\"\nprovider = \"cuda\"\nram_mb = 1\nvram_mb = 1\n";
    let cpu = "[[paths]]\nid = \"c\"\nprovider = \"cpu\"\nram_mb = 1\nvram_mb = 0\n";
    let only = parse(&worker(cuda)).expect("manifest");
    assert_eq!(platform_snapshot(&only, Some(true), Some(false)).gpu_vendor_neutral, Some(false));
    let both = parse(&worker(&format!("{cuda}{cpu}"))).expect("manifest");
    let snap = platform_snapshot(&both, None, Some(true));
    assert_eq!(snap.gpu_vendor_neutral, Some(true));
    assert_eq!(snap.licence_ok, None, "an unknown code licence stays uncertain");
    assert_eq!(snap.model_licence_needs_acceptance, Some(true));
    assert_eq!(snap.local_only, Some(true));
    let none = parse(&worker("")).expect("manifest");
    assert_eq!(platform_snapshot(&none, Some(true), None).gpu_vendor_neutral, None);
}
