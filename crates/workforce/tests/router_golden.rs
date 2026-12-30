//! Golden tests for the F2 Competency Router: filter order, ranking, modes,
//! override, fallback and explainable `DecisionRecord`.

use cfa4_workforce::{
    AdmissionDecision, ApprovalNeed, AutoPolicyRule, CompetencyRouter, ComputePath, DecisionRecord, EvidenceState, HardFilterStage, Health, ModelEligibility,
    OutputContract, PLATFORM_TARGET, PlatformSnapshot, QualityProfile, ResourceProfile, RoutingCandidate, RoutingMode, RoutingOutcome, RoutingRequest,
    RuntimeSnapshot, SecuritySnapshot, SkillState, SoftMetrics, SpecialistProposal, UserOverrideRequest, WorkforceRoleManifest,
};

fn manifest(provider_id: &str, domain: &str, capability: &str) -> WorkforceRoleManifest {
    WorkforceRoleManifest {
        kind: "cfa4.workforce-role/v1".into(),
        provider_id: provider_id.into(),
        version: "1.0.0".into(),
        domains: vec![domain.into()],
        capabilities: vec![capability.into()],
        languages: vec![],
        anti_capabilities: vec!["model.select".into()],
        authority_scope: vec!["editorial.recommend".into()],
        forbidden_authority: vec!["approve".into(), "human_only".into(), "model_select".into(), "resource_allocate".into(), "media_backend_select".into()],
        inputs: vec!["analysis.report".into()],
        outputs: vec!["audio.clean".into()],
        resource_profile: ResourceProfile { cpu_milli: 1000, ram_bytes: 1_073_741_824, gpu: false, vram_bytes: 0 },
        durability: "durable".into(),
        latency_class: "interactive".into(),
        local_only: true,
        network_policy: "none".into(),
        sandbox_profile: "agent-host".into(),
        approval_policy: "none".into(),
        fallbacks: Vec::new(),
        evidence_state: EvidenceState::Verified,
        health: Health::Healthy,
        agent_manifest_id: None,
        skills: Vec::new(),
    }
}

fn quality() -> QualityProfile {
    QualityProfile { precision_milli: 1000, resolution: 1080, quality_milli: 1000, model_tier: 3 }
}

fn candidate(id: &str, latency_ms: u64, performance: u32) -> RoutingCandidate {
    RoutingCandidate {
        candidate_id: id.into(),
        manifest: manifest(id, "audio", "audio.cleanup"),
        output_contract: OutputContract { kind: "audio.clean".into(), schema_id: None },
        platform: PlatformSnapshot {
            target: PLATFORM_TARGET.into(),
            gpu_vendor_neutral: Some(true),
            local_only: Some(true),
            licence_ok: Some(true),
            licence_id: Some("GPL-3.0-or-later".into()),
            model_licence_needs_acceptance: None,
        },
        security: SecuritySnapshot {
            sandbox_available: Some(true),
            access_granted: Some(true),
            sandbox_profile: "agent-host".into(),
            access_level: "local".into(),
        },
        admission: AdmissionDecision::Accept,
        model: ModelEligibility::NotRequired,
        skill_state: SkillState::NotApplicable,
        runtime: RuntimeSnapshot { available: Some(true), compatible: Some(true) },
        metrics: SoftMetrics { latency_ms, performance_milli: performance, success_rate_milli: 900, load_milli: 100 },
        quality: quality(),
        compute_path: ComputePath::Native,
    }
}

fn request() -> RoutingRequest {
    RoutingRequest {
        workplan_id: "wp-doc-1".into(),
        workplan_version: 1,
        subtask_id: "edit-plan".into(),
        domain: "audio".into(),
        required_capabilities: vec!["audio.cleanup".into()],
        languages: vec![],
        task_tags: Vec::new(),
        requested_authorities: vec!["editorial.recommend".into()],
        output_contract: OutputContract { kind: "audio.clean".into(), schema_id: None },
        model_backed: false,
        required_sandbox: "agent-host".into(),
        required_access: "local".into(),
        quality_floor: quality(),
        routing_mode: RoutingMode::Recommend,
        auto_policy: None,
        user_override: None,
        specialist_proposals: Vec::new(),
        approval: ApprovalNeed::None,
        human_only: false,
        quality_downgrade_accepted: false,
        primary_candidate_id: None,
        required_skills: Vec::new(),
        skill_projection: Vec::new(),
    }
}

fn route(req: &RoutingRequest, candidates: &[RoutingCandidate]) -> DecisionRecord {
    CompetencyRouter::new().route(req, candidates).expect("route")
}

#[test]
fn hard_filters_run_in_order_and_soft_ranking_is_deterministic() {
    let mut domain_fail = candidate("aaa-domain", 10, 1000);
    domain_fail.manifest.domains = vec!["editorial".into()];
    domain_fail.manifest.capabilities = vec!["audio.tts".into()];

    let mut cap_fail = candidate("bbb-cap", 10, 1000);
    cap_fail.manifest.capabilities = vec!["audio.tts".into()];

    let slow = candidate("ccc-slow", 400, 700);
    let fast = candidate("ddd-fast", 20, 950);
    let twin_b = candidate("eee-twin-b", 20, 950);
    let twin_a = candidate("eee-twin-a", 20, 950);

    let record = route(&request(), &[twin_b.clone(), slow.clone(), domain_fail.clone(), fast.clone(), cap_fail.clone(), twin_a.clone()]);
    record.verify_digest().expect("digest");
    assert_eq!(record.routing_mode, RoutingMode::Recommend);
    assert_eq!(record.policy_version, "cfa4.competency-router.policy/v1");

    let domain = record.excluded_candidates.iter().find(|item| item.candidate_id == "aaa-domain").expect("domain");
    assert_eq!(domain.stage, HardFilterStage::DomainMatch);
    assert_eq!(domain.stage.step(), 1);

    let cap = record.excluded_candidates.iter().find(|item| item.candidate_id == "bbb-cap").expect("cap");
    assert_eq!(cap.stage, HardFilterStage::CapabilityMatch);
    assert_eq!(cap.stage.step(), 2);

    assert_eq!(record.ranked_alternatives.len(), 4);
    assert_eq!(record.ranked_alternatives[0].candidate_id, "ddd-fast");
    assert_eq!(record.ranked_alternatives[1].candidate_id, "eee-twin-a");
    assert_eq!(record.ranked_alternatives[2].candidate_id, "eee-twin-b");
    assert_eq!(record.ranked_alternatives[0].score, record.ranked_alternatives[1].score);
    match record.outcome {
        RoutingOutcome::Selected { selected } => assert_eq!(selected.candidate_id, "ddd-fast"),
        other => panic!("expected selected, got {other:?}"),
    }

    let again = route(&request(), &[twin_b.clone(), slow.clone(), domain_fail.clone(), fast.clone(), cap_fail.clone(), twin_a.clone()]);
    assert_eq!(record.decision_digest, again.decision_digest);
}

#[test]
fn anti_capability_and_forbidden_authority_always_exclude() {
    let mut anti = candidate("anti-role", 10, 1000);
    anti.manifest.anti_capabilities = vec!["audio".into()];

    let record = route(&request(), &[anti, candidate("ok-role", 30, 800)]);
    let excluded = record.excluded_candidates.iter().find(|item| item.candidate_id == "anti-role").expect("anti");
    assert_eq!(excluded.stage, HardFilterStage::AntiCapabilityFilter);

    let mut req = request();
    req.user_override = Some(UserOverrideRequest { requested_candidate_id: "anti-role".into(), actor: "user-1".into(), reason: "prefer anti".into() });
    let mut anti = candidate("anti-role", 10, 1000);
    anti.manifest.anti_capabilities = vec!["audio".into()];
    let overridden = route(&req, &[anti, candidate("ok-role", 30, 800)]);
    assert!(matches!(overridden.outcome, RoutingOutcome::Blocked { .. }));
    let recorded = overridden.user_override.expect("override");
    assert!(!recorded.accepted);

    let mut req = request();
    req.requested_authorities = vec!["approve".into()];
    let blocked = route(&req, &[candidate("ok-role", 30, 800)]);
    let excluded = blocked.excluded_candidates.iter().find(|item| item.candidate_id == "ok-role").expect("auth");
    assert_eq!(excluded.stage, HardFilterStage::AuthorityFilter);
    assert!(matches!(blocked.outcome, RoutingOutcome::Blocked { .. }));
}

#[test]
fn recommend_is_default_and_auto_requires_audited_opt_in() {
    let candidates = [candidate("role-a", 20, 900)];
    let recommend = route(&request(), &candidates);
    assert_eq!(recommend.routing_mode, RoutingMode::Recommend);
    assert!(!recommend.auto_refused);

    let mut auto = request();
    auto.routing_mode = RoutingMode::Auto;
    let refused = route(&auto, &candidates);
    assert_eq!(refused.routing_mode, RoutingMode::Recommend);
    assert!(refused.auto_refused);

    auto.auto_policy =
        Some(AutoPolicyRule { rule_id: "auto-1".into(), policy_version: "cfa4.competency-router.policy/v1".into(), audited: true, explicit_opt_in: true });
    let allowed = route(&auto, &candidates);
    assert_eq!(allowed.routing_mode, RoutingMode::Auto);
    assert!(!allowed.auto_refused);
    assert!(matches!(allowed.outcome, RoutingOutcome::Selected { .. }));
}

#[test]
fn user_override_accepts_eligible_and_rejects_unsafe() {
    let a = candidate("role-a", 10, 990);
    let b = candidate("role-b", 80, 700);
    let mut req = request();
    req.user_override = Some(UserOverrideRequest { requested_candidate_id: "role-b".into(), actor: "user-1".into(), reason: "prefer b".into() });
    let accepted = route(&req, &[a.clone(), b.clone()]);
    match accepted.outcome {
        RoutingOutcome::Selected { selected } => assert_eq!(selected.candidate_id, "role-b"),
        other => panic!("expected override selection, got {other:?}"),
    }
    assert!(accepted.user_override.expect("ov").accepted);

    let mut unsafe_b = b;
    unsafe_b.platform.local_only = Some(false);
    req.user_override = Some(UserOverrideRequest { requested_candidate_id: "role-b".into(), actor: "user-1".into(), reason: "prefer b".into() });
    let rejected = route(&req, &[a, unsafe_b]);
    assert!(matches!(rejected.outcome, RoutingOutcome::Blocked { .. }));
    assert!(!rejected.user_override.expect("ov").accepted);
}

#[test]
fn fallback_requires_declaration_contract_and_no_silent_downgrade() {
    let mut primary = candidate("primary", 10, 900);
    primary.manifest.evidence_state = EvidenceState::Failed;
    primary.manifest.fallbacks = vec!["backup".into()];

    let backup = candidate("backup", 40, 800);
    let mut req = request();
    req.primary_candidate_id = Some("primary".into());
    let used = route(&req, &[primary.clone(), backup.clone()]);
    match used.outcome {
        RoutingOutcome::Selected { selected } => assert_eq!(selected.candidate_id, "backup"),
        other => panic!("expected fallback, got {other:?}"),
    }
    let trace = used.fallback_used.expect("trace");
    assert_eq!(trace.to_candidate_id, "backup");

    let mut undeclared = request();
    undeclared.primary_candidate_id = Some("primary".into());
    let mut lonely = primary.clone();
    lonely.manifest.fallbacks.clear();
    let blocked = route(&undeclared, &[lonely, backup.clone()]);
    assert!(matches!(blocked.outcome, RoutingOutcome::Blocked { .. }));
    assert!(blocked.fallback_used.is_none());

    let mut mismatch = backup.clone();
    mismatch.output_contract.kind = "other.kind".into();
    let blocked = route(&req, &[primary.clone(), mismatch]);
    assert!(matches!(blocked.outcome, RoutingOutcome::Blocked { .. }));

    let mut lower = backup.clone();
    lower.quality.quality_milli = 100;
    let decision = route(&req, &[primary.clone(), lower]);
    assert!(matches!(decision.outcome, RoutingOutcome::UserDecisionRequired { .. }));

    let mut cpu = backup;
    cpu.compute_path = ComputePath::CpuAiFromMediaHeadroom;
    let blocked = route(&req, &[primary, cpu]);
    assert!(matches!(blocked.outcome, RoutingOutcome::Blocked { .. }));
}

/// Regression (R4.7, István 2026-11-07): an unknown or not yet accepted
/// *model* licence never excludes a candidate; only the code/dependency
/// licence does. Before the fix the router had no such distinction.
#[test]
fn model_licence_never_excludes_a_candidate() {
    for state in [None, Some(true), Some(false)] {
        let mut c = candidate("model-role", 10, 900);
        c.platform.model_licence_needs_acceptance = state;
        let decision = route(&request(), &[c]);
        assert!(decision.excluded_candidates.is_empty(), "model licence state {state:?} must not exclude");
        assert!(!matches!(decision.outcome, RoutingOutcome::Blocked { .. }));
    }
}

fn language_candidate(id: &str, languages: &[&str]) -> RoutingCandidate {
    let mut c = candidate(id, 10, 900);
    c.manifest.languages = languages.iter().map(|l| (*l).to_owned()).collect();
    c
}

#[test]
fn language_filter_keeps_only_candidates_that_cover_every_requested_language() {
    let mut req = request();
    req.languages = vec!["hu".into(), "en".into()];
    let decision = route(&req, &[language_candidate("hu-en", &["hu", "en", "de"]), language_candidate("en-only", &["en"])]);
    assert!(matches!(decision.outcome, RoutingOutcome::Selected { .. }));
    assert_eq!(decision.excluded_candidates.len(), 1);
    assert_eq!(decision.excluded_candidates[0].candidate_id, "en-only");
    assert_eq!(decision.excluded_candidates[0].reason_code, "WF_ROUTE_LANGUAGE");
    assert_eq!(decision.excluded_candidates[0].stage, HardFilterStage::CapabilityMatch);
}

#[test]
fn missing_language_is_a_card_never_a_silent_switch_to_english() {
    let mut req = request();
    req.languages = vec!["hu".into()];
    // An English-only candidate is excluded. An empty language list is language-independent.
    let decision = route(&req, &[language_candidate("en-only", &["en"])]);
    match decision.outcome {
        RoutingOutcome::Blocked { reason_code, .. } => assert_eq!(reason_code, "WF_ROUTE_LANGUAGE"),
        other => panic!("expected the language-not-covered block, got {other:?}"),
    }
    assert_eq!(decision.excluded_candidates.len(), 1);
}

#[test]
fn empty_or_missing_languages_are_language_independent() {
    let mut req = request();
    req.languages = vec!["hu".into()];
    let decision = route(&req, &[language_candidate("undeclared", &[])]);
    assert!(matches!(decision.outcome, RoutingOutcome::Selected { .. }));
    assert!(decision.excluded_candidates.is_empty());
}

#[test]
fn a_task_without_a_language_is_unaffected_by_candidate_languages() {
    let decision = route(&request(), &[language_candidate("hu-only", &["hu"]), language_candidate("none", &[])]);
    assert!(matches!(decision.outcome, RoutingOutcome::Selected { .. }));
    assert!(decision.excluded_candidates.is_empty());
}

#[test]
fn routing_matches_canonical_capability_id_and_mapped_aliases() {
    let mut req = request();
    req.required_capabilities = vec!["AU-024".into()];
    let alias = candidate("alias-role", 10, 900);
    let decision = route(&req, &[alias]);
    assert!(matches!(decision.outcome, RoutingOutcome::Selected { .. }));

    let mut unmapped = request();
    unmapped.required_capabilities = vec!["editorial.plan".into()];
    let mut cand = candidate("unmapped-role", 10, 900);
    cand.manifest.capabilities = vec!["editorial.plan".into()];
    let blocked = route(&unmapped, &[cand]);
    assert!(matches!(blocked.outcome, RoutingOutcome::Blocked { .. }));
    assert_eq!(blocked.excluded_candidates[0].reason_code, "WF_ROUTE_CAPABILITY");
}

#[test]
fn model_needs_acceptance_stays_a_suggestion_and_is_not_selected_for_execution() {
    let mut req = request();
    req.model_backed = true;
    let mut cand = candidate("needs-accept", 10, 900);
    cand.model = ModelEligibility::NeedsAcceptance { model_ref: "align-wav2vec2".into() };
    let decision = route(&req, &[cand]);
    match decision.outcome {
        RoutingOutcome::HumanApprovalRequired { ref proposed, .. } => {
            assert_eq!(proposed.as_ref().expect("proposed").candidate_id, "needs-accept");
        }
        other => panic!("expected human approval before execution, got {other:?}"),
    }
    assert!(!matches!(decision.outcome, RoutingOutcome::Selected { .. }));
}

#[test]
fn conflict_outcomes_cover_wait_block_user_human_and_escalation() {
    let mut waiting = candidate("wait-role", 10, 900);
    waiting.admission = AdmissionDecision::Wait { reason: "gpu lease".into() };
    let wait = route(&request(), &[waiting]);
    assert!(matches!(wait.outcome, RoutingOutcome::WaitForResourceAdmission { .. }));

    let mut licence = candidate("lic-role", 10, 900);
    licence.platform.licence_ok = None;
    let blocked = route(&request(), &[licence]);
    assert!(matches!(blocked.outcome, RoutingOutcome::Blocked { .. }));
    assert_eq!(blocked.excluded_candidates[0].stage, HardFilterStage::PlatformLicenceFilter);

    let mut security = candidate("sec-role", 10, 900);
    security.security.sandbox_available = None;
    let blocked = route(&request(), &[security]);
    assert_eq!(blocked.excluded_candidates[0].stage, HardFilterStage::SecurityFilter);

    let mut low = candidate("low-role", 10, 900);
    low.quality.resolution = 720;
    let user = route(&request(), &[low]);
    assert!(matches!(user.outcome, RoutingOutcome::UserDecisionRequired { .. }));

    let mut human = request();
    human.human_only = true;
    human.approval = ApprovalNeed::Required;
    let approval = route(&human, &[candidate("ok-role", 10, 900)]);
    assert!(matches!(approval.outcome, RoutingOutcome::HumanApprovalRequired { .. }));

    let mut escalate = request();
    escalate.specialist_proposals = vec![
        SpecialistProposal { specialist_id: "spec-a".into(), candidate_id: "role-a".into(), summary: "prefer a".into() },
        SpecialistProposal { specialist_id: "spec-b".into(), candidate_id: "role-b".into(), summary: "prefer b".into() },
    ];
    let record = route(&escalate, &[candidate("role-a", 10, 900), candidate("role-b", 20, 800)]);
    match record.outcome {
        RoutingOutcome::Escalation { differences } => assert_eq!(differences.len(), 2),
        other => panic!("expected escalation, got {other:?}"),
    }
}

#[test]
fn decision_record_serialization_is_secret_free() {
    let record = route(&request(), &[candidate("role-a", 10, 900)]);
    let json = serde_json::to_value(&record).expect("json");
    let text = json.to_string();
    for needle in ["password", "api_key", "token", "media_blob", "raw_media"] {
        assert!(!text.to_ascii_lowercase().contains(needle), "{needle}");
    }
    let parsed: DecisionRecord = serde_json::from_value(json).expect("parse");
    parsed.verify_digest().expect("digest");
}

#[test]
fn remaining_hard_filters_record_their_stage() {
    let mut admission = candidate("adm", 10, 900);
    admission.admission = AdmissionDecision::Reject { reason: "quota".into() };
    let record = route(&request(), &[admission]);
    assert_eq!(record.excluded_candidates[0].stage, HardFilterStage::ResourceAdmission);

    let mut req = request();
    req.model_backed = true;
    let mut model = candidate("mdl", 10, 900);
    model.model = ModelEligibility::Uncertain;
    let record = route(&req, &[model]);
    assert_eq!(record.excluded_candidates[0].stage, HardFilterStage::ModelEligibility);

    let mut evidence = candidate("ev", 10, 900);
    evidence.manifest.evidence_state = EvidenceState::Pending;
    let record = route(&request(), &[evidence]);
    assert_eq!(record.excluded_candidates[0].stage, HardFilterStage::EvidenceConformance);

    let mut health = candidate("hl", 10, 900);
    health.manifest.health = Health::Unavailable;
    let record = route(&request(), &[health]);
    assert_eq!(record.excluded_candidates[0].stage, HardFilterStage::RuntimeHealth);
}
