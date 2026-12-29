//! P1 of `CFA4-DONOR-UPSTASH-WORKFLOW-001`: serializable run state, run profile and failure classes.

use cfa4_workforce::{
    AdmissionDecision, CompletionEvent, DirectorIntent, DirectorPorts, DirectorRunState, DirectorSnapshots, EvidenceState, FailureClass, Health,
    MockAiJobDelegationPort, MockHumanApprovalPort, MockTaskDelegationPort, ModelEligibility, OrchestrationDirector, OutputContract, PLATFORM_TARGET,
    PlatformSnapshot, QualityProfile, ResourceProfile, ResumeOutcome, RetryAllowance, RoutingCandidate, RoutingMode, RunProfile, RunStateDocument,
    RuntimeSnapshot, SecuritySnapshot, SkillState, SoftMetrics, StartPolicy, StepProfile, WorkforceError, WorkforceRegistry, WorkforceRoleManifest,
    retry_delay_ms,
};

fn manifest(provider_id: &str, domain: &str, capability: &str, output: &str) -> WorkforceRoleManifest {
    WorkforceRoleManifest {
        kind: "cfa4.workforce-role/v1".into(),
        provider_id: provider_id.into(),
        version: "1.0.0".into(),
        domains: vec![domain.into()],
        capabilities: vec![capability.into(), "policy.check".into()],
        languages: vec![],
        anti_capabilities: vec!["model.select".into()],
        authority_scope: vec!["editorial.recommend".into()],
        forbidden_authority: vec!["approve".into(), "human_only".into(), "model_select".into(), "resource_allocate".into(), "media_backend_select".into()],
        inputs: vec!["analysis.report".into()],
        outputs: vec![output.into(), "policy.result".into()],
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

fn candidate(id: &str, domain: &str, capability: &str, output: &str) -> RoutingCandidate {
    RoutingCandidate {
        candidate_id: id.into(),
        manifest: manifest(id, domain, capability, output),
        output_contract: OutputContract { kind: output.into(), schema_id: None },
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
        metrics: SoftMetrics { latency_ms: 20, performance_milli: 900, success_rate_milli: 900, load_milli: 100 },
        quality: QualityProfile { precision_milli: 1000, resolution: 1080, quality_milli: 1000, model_tier: 3 },
        compute_path: cfa4_workforce::ComputePath::Native,
    }
}

fn intent(domains: &[&str], caps: &[&str]) -> DirectorIntent {
    DirectorIntent {
        goal: "prepare a short documentary plan".into(),
        project_id: "proj-1".into(),
        project_revision: "rev-1".into(),
        workspace_id: "ws-1".into(),
        parent_task_id: "task-1".into(),
        correlation_id: "corr-1".into(),
        requested_domains: domains.iter().map(|d| (*d).to_owned()).collect(),
        requested_capabilities: caps.iter().map(|c| (*c).to_owned()).collect(),
        languages: Vec::new(),
        model_backed: false,
        routing_mode: RoutingMode::Recommend,
        policy_version: "cfa4.competency-router.policy/v1".into(),
        occurred_at: "2026-12-22T06:00:00Z".into(),
        manual_editing: false,
        handoff_depth: 0,
        nested_agent_spawn: false,
        requested_authorities: Vec::new(),
        quality_floor: QualityProfile { precision_milli: 0, resolution: 0, quality_milli: 0, model_tier: 0 },
        quality_downgrade_accepted: false,
    }
}

fn registry_for(entries: &[(&str, &str, &str, &str)]) -> WorkforceRegistry {
    let mut registry = WorkforceRegistry::new();
    for (id, domain, cap, output) in entries {
        registry.insert(candidate(id, domain, cap, output)).expect("insert");
    }
    registry
}

fn dispatched() -> (cfa4_workforce::DirectorPlanBundle, DirectorRunState) {
    let registry = registry_for(&[("au-1", "audio", "audio.cleanup", "audio.clean")]);
    let director = OrchestrationDirector::new();
    let bundle = director.plan(&intent(&["audio"], &["audio.cleanup"]), &registry, &DirectorSnapshots::default()).expect("plan");
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    let report = director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
    (bundle, report.state)
}

#[test]
fn a_reloaded_run_resumes_like_the_one_in_memory() {
    let (bundle, run) = dispatched();
    let bytes = RunStateDocument::new(run.clone()).to_bytes().expect("bytes");
    let reloaded = RunStateDocument::from_slice(&bytes).expect("read").run;
    assert_eq!(reloaded, run);
    assert_eq!(RunStateDocument::new(reloaded.clone()).to_bytes().expect("bytes"), bytes, "the persisted form is deterministic");

    let frozen = bundle.frozen.as_ref().expect("frozen");
    let event = CompletionEvent {
        event_id: "evt-complete-1".into(),
        correlation_id: "corr-1".into(),
        causation_id: "cause-1".into(),
        workplan_id: frozen.plan().workplan_id.clone(),
        subtask_id: "domain-step".into(),
        graph_digest: frozen.graph_digest().to_owned(),
        succeeded: true,
        timed_out: false,
        evidence_refs: Vec::new(),
    };
    let director = OrchestrationDirector::new();
    let live = director.handle_completion(run, &bundle, &event).expect("live");
    assert_eq!(director.handle_completion(reloaded, &bundle, &event).expect("reloaded"), live);
    let ResumeOutcome::Completed { state } = live else { panic!("expected a completed run") };
    let after = RunStateDocument::from_slice(&RunStateDocument::new(state).to_bytes().expect("bytes")).expect("read").run;
    let replay = director.handle_completion(after, &bundle, &event).expect("replay");
    assert!(matches!(replay, ResumeOutcome::DuplicateIgnored { .. }), "seen events survive the reload");
}

#[test]
fn an_unknown_state_schema_oversize_and_damaged_documents_are_refused() {
    let (_, run) = dispatched();
    let mut document = RunStateDocument::new(run);
    document.state_schema = 2;
    let bytes = document.to_bytes().expect("bytes");
    assert!(matches!(RunStateDocument::from_slice(&bytes), Err(WorkforceError::Version(_))));
    assert_eq!(RunStateDocument::from_slice(&vec![b' '; 1024 * 1024 + 1]), Err(WorkforceError::TooLarge));
    document.state_schema = 1;
    document.run.graph_digest = "not-a-digest".into();
    let bytes = document.to_bytes().expect("bytes");
    assert!(RunStateDocument::from_slice(&bytes).is_err());
    for end in 0..bytes.len().min(200) {
        assert!(RunStateDocument::from_slice(&bytes[..end]).is_err());
    }
}

#[test]
fn run_profile_bounds_references_and_digest() {
    let (bundle, _) = dispatched();
    let plan = bundle.frozen.as_ref().expect("frozen").plan();
    let mut profile = RunProfile::default();
    assert_eq!(profile.digest().expect("digest"), "25a694a98bcc975dbf77375967c8a941386b94db930b716ec11fdec5bc4fa75c");
    let step =
        StepProfile { vram_min_bytes: 2, vram_recommended_bytes: 4, start: StartPolicy::At { at: "2026-12-29T10:00:00Z".into() }, ..StepProfile::default() };
    profile.steps.insert("domain-step".into(), step.clone());
    profile.validate_against(plan).expect("valid");
    let text = serde_json::to_vec(&profile).expect("json");
    assert_eq!(RunProfile::from_slice(&text).expect("read"), profile);

    profile.steps.insert("nope".into(), StepProfile::default());
    assert!(matches!(profile.validate_against(plan), Err(WorkforceError::MissingRef(_))));
    for bad in [
        StepProfile { vram_recommended_bytes: 1, ..step.clone() },
        StepProfile { timeout_ms: Some(0), ..step.clone() },
        StepProfile { priority: Some("x y; rm".into()), ..step.clone() },
        StepProfile { start: StartPolicy::At { at: "tomorrow".into() }, ..step },
    ] {
        profile.steps.insert("domain-step".into(), bad);
        assert!(profile.validate().is_err());
    }
    assert!(RunProfile::from_slice(br#"{"kind":"cfa4.workplan-run-profile/v2"}"#).is_err());
    assert!(RunProfile::from_slice(br#"{"kind":"cfa4.workplan-run-profile/v1","shell":"rm"}"#).is_err());
}

#[test]
fn failure_classes_only_narrow_and_backoff_is_bounded() {
    assert_eq!(FailureClass::TransientInfra.retry_allowance(), RetryAllowance::IfMatrixAllows);
    assert_eq!(FailureClass::Resource.retry_allowance(), RetryAllowance::OnlyWithFallback);
    assert_eq!(FailureClass::Timeout.retry_allowance(), RetryAllowance::OnlyWithoutSideEffect);
    for class in [FailureClass::InvalidInput, FailureClass::UserCancel, FailureClass::Policy, FailureClass::Internal] {
        assert_eq!(class.retry_allowance(), RetryAllowance::Never);
    }
    assert_eq!([0, 1, 2, 3, 6, u32::MAX].map(retry_delay_ms), [2_000, 2_000, 4_000, 8_000, 60_000, 60_000]);
}
