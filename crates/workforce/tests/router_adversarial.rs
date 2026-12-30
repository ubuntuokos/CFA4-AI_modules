//! Adversarial Competency Router tests: override bypass, secrets, skill quarantine,
//! mutated policy and almost-eligible selection.

use cfa4_workforce::{
    AdmissionDecision, ApprovalNeed, CompetencyRouter, ComputePath, EvidenceState, HardFilterStage, Health, ModelEligibility, OutputContract, PLATFORM_TARGET,
    PlatformSnapshot, QualityProfile, ResourceProfile, RoleSkill, RoutingCandidate, RoutingMode, RoutingOutcome, RoutingPolicy, RoutingRequest,
    RuntimeSnapshot, SecuritySnapshot, SkillProjection, SkillState, SoftMetrics, UserOverrideRequest, WorkforceRoleManifest,
};

fn manifest(id: &str) -> WorkforceRoleManifest {
    WorkforceRoleManifest {
        kind: "cfa4.workforce-role/v1".into(),
        provider_id: id.into(),
        version: "1.0.0".into(),
        domains: vec!["audio".into()],
        capabilities: vec!["audio.cleanup".into()],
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

fn candidate(id: &str) -> RoutingCandidate {
    RoutingCandidate {
        candidate_id: id.into(),
        manifest: manifest(id),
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
        domain: "audio".into(),
        required_capabilities: vec!["audio.cleanup".into()],
        languages: vec![],
        task_tags: Vec::new(),
        requested_authorities: vec!["editorial.recommend".into()],
        output_contract: OutputContract { kind: "audio.clean".into(), schema_id: None },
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
        required_skills: Vec::new(),
        skill_projection: Vec::new(),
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

// ---- AC-29: skill-dependent routing (FINAL 1.3, 6.4, 6.5, 7.1/9, 7.4) ----

const SKILL_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SKILL_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn with_skill(id: &str, sha: &str) -> RoutingCandidate {
    let mut cand = candidate(id);
    cand.manifest.skills = vec![RoleSkill { skill_id: sha.into(), input_sha256: sha.into() }];
    cand
}

fn skill_request(sha: &str, state: SkillState, report: Option<&str>) -> RoutingRequest {
    let mut req = request();
    req.required_skills = vec![sha.into()];
    req.skill_projection = vec![SkillProjection { input_sha256: sha.into(), report_id: report.map(str::to_owned), state }];
    req
}

fn blocked_on_evidence(record: &cfa4_workforce::DecisionRecord, candidate_id: &str) {
    assert!(matches!(record.outcome, RoutingOutcome::Blocked { .. }), "{:?}", record.outcome);
    let excluded = record.excluded_candidates.iter().find(|item| item.candidate_id == candidate_id).expect("excluded");
    assert_eq!(excluded.stage, HardFilterStage::EvidenceConformance);
}

#[test]
fn a_requested_skill_needs_allow_list_accepted_state_and_report_id() {
    let router = CompetencyRouter::new();
    let ok = router.route(&skill_request(SKILL_A, SkillState::Accepted, Some("rep-1")), &[with_skill("role-a", SKILL_A)]).expect("route");
    assert!(matches!(ok.outcome, RoutingOutcome::Selected { .. }));
    assert_eq!(ok.skill_basis.len(), 1);
    assert_eq!(ok.skill_basis[0].input_sha256, SKILL_A);
    assert_eq!(ok.skill_basis[0].report_id.as_deref(), Some("rep-1"));
    assert_eq!(ok.skill_basis[0].state, Some(SkillState::Accepted));
    ok.verify_digest().expect("digest");

    // not on the allow-list of the only role
    let record = router.route(&skill_request(SKILL_B, SkillState::Accepted, Some("rep-1")), &[with_skill("role-a", SKILL_A)]).expect("route");
    blocked_on_evidence(&record, "role-a");

    // a role without any allow-list
    let record = router.route(&skill_request(SKILL_A, SkillState::Accepted, Some("rep-1")), &[candidate("role-a")]).expect("route");
    blocked_on_evidence(&record, "role-a");
}

#[test]
fn skill_projection_is_fail_closed() {
    let router = CompetencyRouter::new();
    let cands = [with_skill("role-a", SKILL_A)];
    for state in [SkillState::Quarantined, SkillState::Rejected, SkillState::NotApplicable] {
        let record = router.route(&skill_request(SKILL_A, state, Some("rep-1")), &cands).expect("route");
        blocked_on_evidence(&record, "role-a");
    }
    // ACCEPTED but no report_id: the router excludes as a second check
    let record = router.route(&skill_request(SKILL_A, SkillState::Accepted, None), &cands).expect("route");
    blocked_on_evidence(&record, "role-a");
    // no projection at all
    let mut req = request();
    req.required_skills = vec![SKILL_A.into()];
    let record = router.route(&req, &cands).expect("route");
    blocked_on_evidence(&record, "role-a");
}

#[test]
fn every_requested_skill_must_pass_and_a_good_role_is_still_chosen() {
    let router = CompetencyRouter::new();
    let mut req = skill_request(SKILL_A, SkillState::Accepted, Some("rep-1"));
    req.required_skills.push(SKILL_B.into());
    req.skill_projection.push(SkillProjection { input_sha256: SKILL_B.into(), report_id: Some("rep-2".into()), state: SkillState::Accepted });
    let mut both = with_skill("role-both", SKILL_A);
    both.manifest.skills.push(RoleSkill { skill_id: SKILL_B.into(), input_sha256: SKILL_B.into() });
    let record = router.route(&req, &[with_skill("role-one", SKILL_A), both]).expect("route");
    match &record.outcome {
        RoutingOutcome::Selected { selected } => assert_eq!(selected.candidate_id, "role-both"),
        other => panic!("{other:?}"),
    }
    assert_eq!(record.skill_basis.len(), 2);
}

#[test]
fn user_override_cannot_bypass_a_skill_exclusion() {
    let mut req = skill_request(SKILL_A, SkillState::Quarantined, Some("rep-1"));
    req.user_override = Some(UserOverrideRequest { requested_candidate_id: "role-a".into(), actor: "user-1".into(), reason: "force".into() });
    let record = CompetencyRouter::new().route(&req, &[with_skill("role-a", SKILL_A)]).expect("route");
    assert!(matches!(record.outcome, RoutingOutcome::Blocked { .. }));
    assert!(!record.user_override.expect("override").accepted);
}

#[test]
fn without_a_skill_request_behaviour_and_record_shape_stay_the_same() {
    let record = CompetencyRouter::new().route(&request(), &[with_skill("role-a", SKILL_A)]).expect("route");
    assert!(matches!(record.outcome, RoutingOutcome::Selected { .. }));
    assert!(record.skill_basis.is_empty());
    let json = serde_json::to_string(&record).expect("json");
    assert!(!json.contains("skill_basis"));
    let plain = serde_json::to_string(&candidate("role-a").manifest).expect("json");
    assert!(!plain.contains("skills"));
    let req_json = serde_json::to_string(&request()).expect("json");
    assert!(!req_json.contains("required_skills") && !req_json.contains("skill_projection"));
}

#[test]
fn malformed_skill_lists_are_refused() {
    let bad = |skills: Vec<RoleSkill>| {
        let mut m = manifest("role-a");
        m.skills = skills;
        m.validate().expect_err("refused")
    };
    let skill = |id: &str, sha: &str| RoleSkill { skill_id: id.into(), input_sha256: sha.into() };
    bad(vec![skill("aaaa", "aaaa")]); // prefix
    bad(vec![skill(SKILL_A, SKILL_B)]); // id differs from hash
    bad(vec![skill(&SKILL_A.to_uppercase(), &SKILL_A.to_uppercase())]); // not lowercase
    bad(vec![skill(SKILL_A, SKILL_A), skill(SKILL_A, SKILL_A)]); // duplicate
    bad((0..65).map(|i| skill(&format!("{i:064x}"), &format!("{i:064x}"))).collect()); // more than 64
    let mut req = request();
    req.required_skills = vec!["xyz".into()];
    CompetencyRouter::new().route(&req, &[candidate("role-a")]).expect_err("short skill id in the request");
}
