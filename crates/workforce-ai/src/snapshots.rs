// SPDX-License-Identifier: GPL-3.0-or-later
//! Snapshot providers (N4): turn the decisions of the AI authorities into the snapshots the Competency Router
//! consumes. Every function is pure and fail-closed: what an authority did not decide stays `Uncertain`/`None`,
//! never a guess in favour of the candidate. `cfa4-workforce` never calls these authorities itself.

use cfa4_ai_admission::Decision;
use cfa4_ai_model_registry::manifest::WorkerManifest;
use cfa4_ai_model_registry::route::{Candidate, Code};
use cfa4_workforce::{AdmissionDecision, EvidenceState, ModelEligibility, PLATFORM_TARGET, PlatformSnapshot};

/// Longest reason text copied into a snapshot.
pub const MAX_REASON_CHARS: usize = 256;

/// What the route selection says about one candidate, split into the router's two snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteSnapshots {
    pub model: ModelEligibility,
    pub admission: AdmissionDecision,
    /// The model licence still needs the user's one-time acceptance (R4.7). Informational: never excludes.
    pub model_licence_needs_acceptance: Option<bool>,
}

fn reason(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(MAX_REASON_CHARS).collect()
}

/// Model eligibility and admission of one route candidate (J11 `route_decision`).
///
/// A model that only needs the user's acceptance stays a suggestion (`NeedsAcceptance`) and is not
/// executable until the one-time `human_only` acceptance. A missing or blocked model is ineligible; a missing
/// model is never downloaded automatically. Waiting for resources or for an approval is `Wait`, not a rejection.
pub fn route_snapshots(candidate: &Candidate) -> RouteSnapshots {
    let model_ref = || candidate.implementation.clone();
    let name = candidate.code.name();
    let (model, admission, acceptance) = match candidate.code {
        Code::Runnable => (ModelEligibility::Eligible { model_ref: model_ref() }, AdmissionDecision::Accept, Some(false)),
        Code::ModelNeedsAcceptance => (ModelEligibility::NeedsAcceptance { model_ref: model_ref() }, AdmissionDecision::Accept, Some(true)),
        Code::Waiting | Code::NeedsApproval | Code::NeedsApprovalAfterFailure => (
            ModelEligibility::Eligible { model_ref: model_ref() },
            AdmissionDecision::Wait { reason: reason(&format!("{name}: {}", candidate.detail)) },
            Some(false),
        ),
        Code::ModelMissing | Code::ModelBlocked => (ModelEligibility::Ineligible { reason: reason(name) }, AdmissionDecision::Uncertain, None),
        Code::Excluded
        | Code::OtherPinned
        | Code::BehaviourNeedsPin
        | Code::LanguageNotCovered
        | Code::NoValidatedPath
        | Code::InvalidPaths
        | Code::DoesNotFit => (ModelEligibility::Uncertain, AdmissionDecision::Reject { reason: reason(&format!("{name}: {}", candidate.detail)) }, None),
    };
    RouteSnapshots { model, admission, model_licence_needs_acceptance: acceptance }
}

/// The `cfa4-ai-admission` decision as the router's admission snapshot. The reservation of an `Admit` is not
/// touched: it stays with its owner.
pub fn admission_snapshot(decision: &Decision) -> AdmissionDecision {
    match decision {
        Decision::Admit { .. } => AdmissionDecision::Accept,
        Decision::Defer { reason: text, .. } => AdmissionDecision::Wait { reason: reason(text) },
        Decision::Reject { reason: text, .. } => AdmissionDecision::Reject { reason: reason(text) },
    }
}

/// Evidence of a role from the closing gate: `Some(true)` verified, `Some(false)` failed, `None` not yet run.
/// A projection alone is never verified.
pub fn evidence_state(gate_passed: Option<bool>) -> EvidenceState {
    match gate_passed {
        Some(true) => EvidenceState::Verified,
        Some(false) => EvidenceState::Failed,
        None => EvidenceState::Pending,
    }
}

/// Platform snapshot of an installed worker.
///
/// `code_licence_ok` is the code/dependency licence verdict of the intake (R3); it is not derived here and
/// `None` stays uncertain. GPU vendor neutrality (R5.3) holds when some path is not NVIDIA-only: a CPU, ROCm,
/// MIGraphX or OpenVINO path exists. A manifest without paths is uncertain.
pub fn platform_snapshot(worker: &WorkerManifest, code_licence_ok: Option<bool>, model_needs_acceptance: Option<bool>) -> PlatformSnapshot {
    let providers: Vec<&str> = worker.paths.iter().filter_map(|path| path.get("provider").and_then(toml::Value::as_str)).collect();
    let gpu_vendor_neutral = if providers.is_empty() { None } else { Some(providers.iter().any(|p| !matches!(*p, "cuda" | "tensorrt"))) };
    PlatformSnapshot {
        target: PLATFORM_TARGET.to_owned(),
        gpu_vendor_neutral,
        local_only: Some(true),
        licence_ok: code_licence_ok,
        licence_id: None,
        model_licence_needs_acceptance: model_needs_acceptance,
    }
}
