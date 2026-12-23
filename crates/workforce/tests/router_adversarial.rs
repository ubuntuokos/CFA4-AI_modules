//! Adversarial Competency Router tests: override bypass, secrets, skill quarantine,
//! mutated policy and almost-eligible selection.

use cfa4_workforce::{
    AdmissionDecision, ApprovalNeed, CompetencyRouter, ComputePath, EvidenceState, HardFilterStage, Health, ModelEligibility, OutputContract, PLATFORM_TARGET,
    PlatformSnapshot, QualityProfile, ResourceProfile, RoutingCandidate, RoutingMode, RoutingOutcome, RoutingPolicy, RoutingRequest, RuntimeSnapshot,
    SecuritySnapshot, SkillState, SoftMetrics, UserOverrideRequest, WorkforceRoleManifest,
};

fn manifest(id: &str) -> WorkforceRoleManifest {
    WorkforceRoleManifest {
        kind: "cfa4.workforce-role/v1".into(),
        provider_id: id.into(),
        version: "1.0.0".into(),
        domains: vec!["editorial".into()],
        capabilities: vec!["editorial.plan".into()],
        languages: vec![],
        anti_capabilities: vec!["model.select".into()],
        authority_scope: vec!["editorial.recommend".into()],
        forbidden_authority: vec!["approve".into(), "human_only".into(), "model_select".into(), "resource_allocate".into(), "media_backend_select".into()],
        inputs: vec!["analysis.report".into()],
        outputs: vec!["editorial.plan".into()],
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
    }
}

fn candidate(id: &str) -> RoutingCandidate {
    RoutingCandidate {
        candidate_id: id.into(),
        manifest: manifest(id),
        output_contract: OutputContract { kind: "editorial.plan".into(), schema_id: None },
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
        skill_state: SkillState::Accepted,
        runtime: RuntimeSnapshot { available: Some(true), compatible: Some(true) },
        metrics: SoftMetrics { latency_ms: 20, performance_milli: 900, success_rate_milli: 900, load_milli: 50 },
        quality: QualityProfile { precision_milli: 1000, resolution: 1080, quality_milli: 1000, model_tier: 3 },
        compute_path: ComputePath::Native,
    }
}

fn request() -> RoutingRequest {
    RoutingRequest {
        workplan_id: "wp-doc-1".into(),
        workplan_version: 1,
        subtask_id: "edit-plan".into(),
        domain: "editorial".into(),
        required_capabilities: vec!["editorial.plan".into()],
        languages: vec![],
        task_tags: Vec::new(),
        requested_authorities: vec!["editorial.recommend".into()],
        output_contract: OutputContract { kind: "editorial.plan".into(), schema_id: None },
        model_backed: false,
        required_sandbox: "agent-host".into(),
        required_access: "local".into(),
        quality_floor: QualityProfile { precision_milli: 1000, resolution: 1080, quality_milli: 1000, model_tier: 3 },
        routing_mode: RoutingMode::Recommend,
        auto_policy: None,
        user_override: None,
        specialist_proposals: Vec::new(),
        approval: ApprovalNeed::None,
        human_only: false,
        quality_downgrade_accepted: false,
        primary_candidate_id: None,
    }
}

#[test]
fn quarantined_and_rejected_skills_cannot_be_overridden() {
    for state in [SkillState::Quarantined, SkillState::Rejected] {
        let mut bad = candidate("bad-skill");
        bad.skill_state = state;
        let mut req = request();
        req.user_override = Some(UserOverrideRequest { requested_candidate_id: "bad-skill".into(), actor: "user-1".into(), reason: "force skill".into() });
        let record = CompetencyRouter::new().route(&req, &[bad, candidate("good-skill")]).expect("route");
        assert!(matches!(record.outcome, RoutingOutcome::Blocked { .. }));
        let excluded = record.excluded_candidates.iter().find(|item| item.candidate_id == "bad-skill").expect("ex");
        assert_eq!(excluded.stage, HardFilterStage::EvidenceConformance);
        assert!(!record.user_override.expect("ov").accepted);
    }
}

#[test]
fn almost_eligible_candidate_is_never_selected() {
    let mut pending = candidate("pending-role");
    pending.manifest.evidence_state = EvidenceState::Pending;
    pending.metrics.performance_milli = 1000;
    let record = CompetencyRouter::new().route(&request(), &[pending]).expect("route");
    assert!(matches!(record.outcome, RoutingOutcome::Blocked { .. }));
    assert!(record.selected.is_none());
}

#[test]
fn mutated_ranking_weights_are_rejected() {
    let policy = RoutingPolicy { weight_latency: 90, ..RoutingPolicy::default() };
    let err = CompetencyRouter::with_policy(policy).expect_err("weights");
    assert_eq!(err.code(), "WF_ROUTING");
}

#[test]
fn secret_override_reason_is_rejected_by_scan_on_seal() {
    let mut req = request();
    req.user_override = Some(UserOverrideRequest { requested_candidate_id: "role-a".into(), actor: "user-1".into(), reason: "run bash -c id".into() });
    let err = CompetencyRouter::new().route(&req, &[candidate("role-a")]).expect_err("injection");
    assert_eq!(err.code(), "WF_CODE_INJECTION");
}

#[test]
fn wait_is_not_rewritten_as_failed() {
    let mut waiting = candidate("wait-role");
    waiting.admission = AdmissionDecision::Wait { reason: "vram".into() };
    let record = CompetencyRouter::new().route(&request(), &[waiting]).expect("route");
    assert!(matches!(record.outcome, RoutingOutcome::WaitForResourceAdmission { .. }));
    assert!(!matches!(record.outcome, RoutingOutcome::Blocked { .. }));
}

#[test]
fn manifest_rejects_unsupported_and_duplicate_languages() {
    for bad in [vec!["xx".to_owned()], vec!["hu".to_owned(), "hu".to_owned()], vec!["HU".to_owned()], vec![String::new()]] {
        let mut m = manifest("lang-role");
        m.languages = bad.clone();
        assert!(m.validate().is_err(), "{bad:?} must be rejected");
    }
    let mut ok = manifest("lang-role");
    ok.languages = vec!["hu".into(), "en".into(), "zh-hant".into()];
    assert!(ok.validate().is_ok());
}
