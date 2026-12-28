//! Adversarial F3a Director tests: R5.12, handoff depth, forbidden scopes,
//! blocked routing, resource wait, quality downgrade and fail-closed resume.

use cfa4_workforce::{
    ActorKind, AdmissionDecision, CompletionEvent, DelegationStatus, DirectorIntent, DirectorPorts, DirectorSnapshots, EvidenceState, Health, HumanDecision,
    HumanDecisionKind, MockAiJobDelegationPort, MockHumanApprovalPort, MockTaskDelegationPort, ModelEligibility, OrchestrationDirector, OutputContract,
    PLATFORM_TARGET, PlatformSnapshot, QualityProfile, ResourceProfile, RoutingCandidate, RoutingMode, RoutingOutcome, RuntimeSnapshot, SecuritySnapshot,
    SkillState, SoftMetrics, WorkforceError, WorkforceRegistry, WorkforceRoleManifest,
};

fn manifest(provider_id: &str, domain: &str, capability: &str, output: &str) -> WorkforceRoleManifest {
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
        outputs: vec![output.into()],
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
        manifest: manifest(id, "editorial", "editorial.plan", "editorial.plan"),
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
        skill_state: SkillState::NotApplicable,
        runtime: RuntimeSnapshot { available: Some(true), compatible: Some(true) },
        metrics: SoftMetrics { latency_ms: 20, performance_milli: 900, success_rate_milli: 900, load_milli: 100 },
        quality: QualityProfile { precision_milli: 1000, resolution: 1080, quality_milli: 1000, model_tier: 3 },
        compute_path: cfa4_workforce::ComputePath::Native,
    }
}

fn intent() -> DirectorIntent {
    DirectorIntent {
        goal: "edit the sequence".into(),
        project_id: "proj-1".into(),
        project_revision: "rev-1".into(),
        workspace_id: "ws-1".into(),
        parent_task_id: "task-1".into(),
        correlation_id: "corr-1".into(),
        requested_domains: vec!["editorial".into()],
        requested_capabilities: vec!["editorial.plan".into()],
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

fn registry_ok() -> WorkforceRegistry {
    let mut registry = WorkforceRegistry::new();
    registry.insert(candidate("edit-1")).expect("insert");
    registry
}

fn human_decision(actor: ActorKind) -> HumanDecision {
    HumanDecision {
        actor,
        decision: HumanDecisionKind::Approved,
        decided_by: "user-1".into(),
        reason: "reviewed".into(),
        decided_at: "2026-12-22T06:10:00Z".into(),
        policy_version: "cfa4.competency-router.policy/v1".into(),
    }
}

#[test]
fn recursive_handoff_and_nested_spawn_are_rejected() {
    let director = OrchestrationDirector::new();
    let mut nested = intent();
    nested.handoff_depth = 2;
    let err = director.plan(&nested, &registry_ok(), &DirectorSnapshots::default()).expect_err("depth");
    assert_eq!(err.code(), "WF_HANDOFF_DEPTH");

    let mut spawn = intent();
    spawn.nested_agent_spawn = true;
    let err = director.plan(&spawn, &registry_ok(), &DirectorSnapshots::default()).expect_err("spawn");
    assert_eq!(err.code(), "WF_HANDOFF_DEPTH");
}

#[test]
fn forbidden_director_scopes_are_rejected() {
    let director = OrchestrationDirector::new();
    for scope in ["model_select", "resource_allocate", "media_backend_select", "db_write", "shell", "human_only", "project_mutate_direct"] {
        let mut intent = intent();
        intent.requested_authorities = vec![scope.into()];
        let err = director.plan(&intent, &registry_ok(), &DirectorSnapshots::default()).expect_err(scope);
        assert_eq!(err.code(), "WF_FORBIDDEN_SCOPE", "{scope}");
    }
}

#[test]
fn unknown_domain_does_not_guess() {
    let mut intent = intent();
    intent.requested_domains = vec!["not-a-domain".into()];
    intent.requested_capabilities.clear();
    let err = OrchestrationDirector::new().plan(&intent, &registry_ok(), &DirectorSnapshots::default()).expect_err("unknown");
    assert_eq!(err.code(), "WF_AMBIGUOUS_INTENT");
}

#[test]
fn missing_competency_blocks_without_delegation() {
    let director = OrchestrationDirector::new();
    let bundle = director.plan(&intent(), &WorkforceRegistry::new(), &DirectorSnapshots::default()).expect("plan");
    assert!(bundle.blockers.iter().any(|b| b.outcome == "blocked"));
    assert!(matches!(bundle.bindings[0].decision.outcome, RoutingOutcome::Blocked { .. }));
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    let report = director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
    assert!(tasks.submitted.is_empty());
    assert!(ai.submitted.is_empty());
    assert!(report.acks.is_empty());
}

#[test]
fn resource_wait_is_not_failed_and_sends_no_task() {
    let director = OrchestrationDirector::new();
    let mut snapshots = DirectorSnapshots::default();
    snapshots.admission.insert("edit-1".into(), AdmissionDecision::Wait { reason: "gpu lease".into() });
    let bundle = director.plan(&intent(), &registry_ok(), &snapshots).expect("plan");
    assert!(matches!(bundle.bindings[0].decision.outcome, RoutingOutcome::WaitForResourceAdmission { .. }));
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    let report = director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
    assert!(tasks.submitted.is_empty());
    assert!(matches!(report.state.instance.state, cfa4_workforce::WorkPlanState::Waiting { reason: cfa4_workforce::WaitReason::ResourceLease }));
}

#[test]
fn quality_downgrade_requires_user_decision() {
    let director = OrchestrationDirector::new();
    let mut intent = intent();
    intent.quality_floor = QualityProfile { precision_milli: 1000, resolution: 2160, quality_milli: 1000, model_tier: 3 };
    let bundle = director.plan(&intent, &registry_ok(), &DirectorSnapshots::default()).expect("plan");
    assert!(matches!(bundle.bindings[0].decision.outcome, RoutingOutcome::UserDecisionRequired { .. }));
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
    assert!(tasks.submitted.is_empty());
}

#[test]
fn director_or_agent_cannot_self_approve_human_gate() {
    let director = OrchestrationDirector::new();
    let mut intent = intent();
    intent.requested_domains = vec!["delivery".into()];
    intent.requested_capabilities = vec!["media.delivery".into()];
    let mut registry = WorkforceRegistry::new();
    let mut cand = candidate("del-1");
    cand.manifest.domains = vec!["delivery".into()];
    cand.manifest.capabilities = vec!["media.delivery".into()];
    cand.manifest.outputs = vec!["delivery.package".into()];
    cand.output_contract.kind = "delivery.package".into();
    registry.insert(cand).expect("insert");
    let bundle = director.plan(&intent, &registry, &DirectorSnapshots::default()).expect("plan");
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
    assert!(!human.registered.is_empty());
    let gate_id = human.registered[0].gate_id.clone();
    let err = director.resolve_human_gate(&mut human, &gate_id, &human_decision(ActorKind::Agent)).expect_err("agent");
    assert_eq!(err.code(), "WF_HUMAN_ONLY");
    let err = director.resolve_human_gate(&mut human, &gate_id, &human_decision(ActorKind::Cli)).expect_err("cli");
    assert_eq!(err.code(), "WF_HUMAN_ONLY");
    let kind = director.resolve_human_gate(&mut human, &gate_id, &human_decision(ActorKind::Human)).expect("human");
    assert_eq!(kind, HumanDecisionKind::Approved);
}

#[test]
fn mismatched_graph_digest_or_correlation_fails_closed() {
    let director = OrchestrationDirector::new();
    let bundle = director.plan(&intent(), &registry_ok(), &DirectorSnapshots::default()).expect("plan");
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    let dispatched =
        director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
    let frozen = bundle.frozen.as_ref().expect("frozen");
    let mut bad_digest = CompletionEvent {
        event_id: "evt-complete-1".into(),
        correlation_id: "corr-1".into(),
        causation_id: "cause-1".into(),
        workplan_id: frozen.plan().workplan_id.clone(),
        subtask_id: "domain-step".into(),
        graph_digest: "0".repeat(64),
        succeeded: true,
        timed_out: false,
        evidence_refs: Vec::new(),
    };
    let err = director.handle_completion(dispatched.state.clone(), &bundle, &bad_digest).expect_err("digest");
    assert_eq!(err, WorkforceError::GraphDigestMismatch);

    bad_digest.graph_digest = frozen.graph_digest().to_owned();
    bad_digest.correlation_id = "corr-other".into();
    let err = director.handle_completion(dispatched.state, &bundle, &bad_digest).expect_err("corr");
    assert_eq!(err.code(), "WF_CORRELATION");
}

#[test]
fn timeout_requires_reconciliation() {
    let director = OrchestrationDirector::new();
    let bundle = director.plan(&intent(), &registry_ok(), &DirectorSnapshots::default()).expect("plan");
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    let dispatched =
        director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
    let frozen = bundle.frozen.as_ref().expect("frozen");
    let event = CompletionEvent {
        event_id: "evt-timeout-1".into(),
        correlation_id: "corr-1".into(),
        causation_id: "cause-1".into(),
        workplan_id: frozen.plan().workplan_id.clone(),
        subtask_id: "domain-step".into(),
        graph_digest: frozen.graph_digest().to_owned(),
        succeeded: false,
        timed_out: true,
        evidence_refs: Vec::new(),
    };
    let outcome = director.handle_completion(dispatched.state, &bundle, &event).expect("timeout");
    assert!(matches!(outcome, cfa4_workforce::ResumeOutcome::RequiresReconciliation { .. }));
}

#[test]
fn waiting_admission_ack_is_not_a_second_queue() {
    let mut tasks = MockTaskDelegationPort::default();
    tasks.set_next_status(DelegationStatus::WaitingAdmission);
    let director = OrchestrationDirector::new();
    let bundle = director.plan(&intent(), &registry_ok(), &DirectorSnapshots::default()).expect("plan");
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    let report = director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
    assert_eq!(report.acks[0].status, DelegationStatus::WaitingAdmission);
}
