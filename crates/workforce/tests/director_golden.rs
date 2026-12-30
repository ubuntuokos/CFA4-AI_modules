//! Golden tests for the F3a Orchestration Director: classification, WorkPlan
//! decomposition, routing bindings, dispatch, idempotent resume and summary.

use cfa4_workforce::{
    AdmissionDecision, CompletionEvent, DelegationClass, DelegationStatus, DirectorIntent, DirectorPorts, DirectorSnapshots, EvidenceState, Health,
    MockAiJobDelegationPort, MockHumanApprovalPort, MockTaskDelegationPort, ModelEligibility, OrchestrationDirector, OutputContract, PLATFORM_TARGET,
    PlatformSnapshot, QualityProfile, ResourceProfile, ResumeOutcome, RoutingCandidate, RoutingMode, RuntimeSnapshot, SecuritySnapshot, SkillState,
    SoftMetrics, WaitReason, WorkPlanState, WorkforceRegistry, WorkforceRoleManifest,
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

#[test]
fn manual_editing_does_not_require_the_director() {
    let mut intent = intent(&["manual-edit"], &["engine.cut"]);
    intent.manual_editing = true;
    assert!(!OrchestrationDirector::requires_director(&intent));
    let bundle = OrchestrationDirector::new().plan(&intent, &WorkforceRegistry::new(), &DirectorSnapshots::default()).expect("plan");
    assert_eq!(bundle.classification, DelegationClass::ManualBypass);
    assert!(bundle.frozen.is_none());
}

#[test]
fn purely_creative_intent_delegates_directly_to_creative_workflow_engine() {
    let registry = registry_for(&[("creative-1", "creative-ai-workflow", "creative.workflow.story_and_storyboard", "creative.plan")]);
    let bundle = OrchestrationDirector::new()
        .plan(&intent(&["creative-ai-workflow"], &["creative.workflow.story_and_storyboard"]), &registry, &DirectorSnapshots::default())
        .expect("plan");
    match bundle.classification {
        DelegationClass::SingleDomain { domain, target } => {
            assert_eq!(domain, "creative-ai-workflow");
            assert_eq!(target, "creative-workflow-engine");
        }
        other => panic!("expected single-domain creative delegation, got {other:?}"),
    }
    let plan = bundle.frozen.expect("frozen").plan().clone();
    assert!(plan.domains.iter().all(|d| d != "media-production"));
    assert!(plan.subtasks.iter().all(|s| s.domain != "media-production"));
    assert!(plan.subtasks.iter().any(|s| s.capability.as_deref() == Some("creative.workflow.story_and_storyboard")));
    assert!(!bundle.bindings.is_empty());
    bundle.bindings[0].decision.verify_digest().expect("digest");
}

#[test]
fn single_editorial_domain_is_a_direct_command() {
    let registry = registry_for(&[("edit-1", "editorial", "editorial.plan", "editorial.plan")]);
    let bundle = OrchestrationDirector::new().plan(&intent(&["editorial"], &["editorial.plan"]), &registry, &DirectorSnapshots::default()).expect("plan");
    match bundle.classification {
        DelegationClass::DirectCommand { domain, .. } => assert_eq!(domain, "editorial"),
        other => panic!("expected direct command, got {other:?}"),
    }
}

#[test]
fn multi_domain_intent_builds_immutable_workplan_with_decision_records() {
    let registry = registry_for(&[
        ("mi-1", "media-intelligence", "media.asset.analyze", "analysis.report"),
        ("cr-1", "creative-ai-workflow", "creative.workflow.story_and_storyboard", "creative.plan"),
        ("au-1", "audio", "audio.cleanup", "audio.clean"),
        ("ed-1", "editorial", "editorial.plan", "editorial.plan"),
        ("de-1", "delivery", "media.delivery", "delivery.package"),
    ]);
    let intent = intent(
        &["media-intelligence", "creative-ai-workflow", "audio", "editorial", "delivery"],
        &["media.asset.analyze", "creative.workflow.story_and_storyboard", "audio.cleanup", "editorial.plan", "media.delivery"],
    );
    let director = OrchestrationDirector::new();
    let bundle = director.plan(&intent, &registry, &DirectorSnapshots::default()).expect("plan");
    assert_eq!(bundle.classification, DelegationClass::CrossDomainWorkPlan);
    let frozen = bundle.frozen.as_ref().expect("frozen");
    frozen.plan().verify_pinned_digests().expect("pin");
    assert_eq!(bundle.graph_digest.as_deref(), Some(frozen.graph_digest()));
    assert!(frozen.plan().subtasks.iter().any(|s| s.id == "ingest-analysis"));
    assert!(frozen.plan().subtasks.iter().any(|s| s.id == "creative-story-plan"));
    assert!(frozen.plan().subtasks.iter().any(|s| s.id == "delivery-gate" && s.human_only));
    let editorial = frozen.plan().subtasks.iter().find(|s| s.id == "editorial-plan").expect("editorial");
    assert!(editorial.depends_on.iter().any(|d| d == "creative-story-plan"));
    assert!(editorial.depends_on.iter().any(|d| d == "audio-cleanup"));
    for subtask in frozen.plan().subtasks.iter().filter(|s| matches!(s.node_type, cfa4_workforce::NodeType::Action)) {
        assert!(subtask.idempotency_key.as_ref().is_some_and(|k| k.len() == 64));
        assert!(bundle.bindings.iter().any(|b| b.subtask_id == subtask.id));
    }
    let again = director.plan(&intent, &registry, &DirectorSnapshots::default()).expect("again");
    assert_eq!(bundle.graph_digest, again.graph_digest);
    assert_eq!(bundle.bindings[0].decision.decision_digest, again.bindings[0].decision.decision_digest);
}

#[test]
fn dispatch_delegates_ready_steps_waits_and_emits_secret_free_events() {
    let registry = registry_for(&[("au-1", "audio", "audio.cleanup", "audio.clean")]);
    let director = OrchestrationDirector::new();
    let bundle = director.plan(&intent(&["audio"], &["audio.cleanup"]), &registry, &DirectorSnapshots::default()).expect("plan");
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    let report = director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
    assert_eq!(tasks.submitted.len(), 1);
    assert!(ai.submitted.is_empty());
    assert_eq!(report.acks[0].status, DelegationStatus::Accepted);
    assert!(matches!(report.state.instance.state, WorkPlanState::Waiting { reason: WaitReason::ExternalEvent }));
    assert!(!report.state.events.is_empty());
    for event in &report.state.events {
        event.validate().expect("event");
        let text = serde_json::to_value(event).expect("json").to_string().to_ascii_lowercase();
        for needle in ["password", "api_key", "media_blob", "raw_media"] {
            assert!(!text.contains(needle), "{needle}");
        }
    }
    let again = director
        .dispatch_ready_steps(report.state.clone(), &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human })
        .expect("redispatch");
    assert_eq!(tasks.submitted.len(), 1, "duplicate dispatch must not double-execute");
    assert!(!again.skipped_idempotent.is_empty() || tasks.submitted.len() == 1);
}

#[test]
fn completion_resume_is_idempotent_and_summarize_collects_evidence() {
    let registry = registry_for(&[("au-1", "audio", "audio.cleanup", "audio.clean")]);
    let director = OrchestrationDirector::new();
    let bundle = director.plan(&intent(&["audio"], &["audio.cleanup"]), &registry, &DirectorSnapshots::default()).expect("plan");
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    let dispatched =
        director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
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
        evidence_refs: vec!["evidence.report.1".into()],
    };
    let resumed = director.handle_completion(dispatched.state, &bundle, &event).expect("complete");
    let state = match resumed {
        ResumeOutcome::Completed { state } | ResumeOutcome::Resumed { state, .. } => state,
        other => panic!("expected resume, got {other:?}"),
    };
    let replay = director.handle_completion(state.clone(), &bundle, &event).expect("replay");
    assert!(matches!(replay, ResumeOutcome::DuplicateIgnored { .. }));
    let summary = director.summarize(&state, &bundle);
    assert!(summary.evidence_refs.iter().any(|e| e == "evidence.report.1"));
    assert!(!summary.text.is_empty());
}

#[test]
fn ai_specialist_step_uses_ai_job_port_with_manifest_id_only() {
    let mut registry = WorkforceRegistry::new();
    let mut cand = candidate("ai-1", "audio", "audio.cleanup", "audio.clean");
    cand.manifest.agent_manifest_id = Some("assistant".into());
    registry.insert(cand).expect("insert");
    let director = OrchestrationDirector::new();
    let bundle = director.plan(&intent(&["audio"], &["audio.cleanup"]), &registry, &DirectorSnapshots::default()).expect("plan");
    let run = director.start_run(&bundle, "corr-1").expect("run");
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    director.dispatch_ready_steps(run, &bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human }).expect("dispatch");
    assert!(tasks.submitted.is_empty());
    assert_eq!(ai.submitted.len(), 1);
    assert_eq!(ai.submitted[0].agent_manifest_id, "assistant");
    assert_eq!(ai.submitted[0].handoff_depth, 1);
    assert!(!ai.submitted[0].human_only);
    assert_eq!(ai.submitted[0].capability, "audio.cleanup");
    assert_eq!(ai.submitted[0].implementation, bundle.bindings[0].decision.selected.as_ref().map(|s| s.provider_id.clone()).unwrap_or_default());
    assert_eq!(
        (ai.submitted[0].job_class.as_deref(), ai.submitted[0].seed, ai.submitted[0].device, ai.submitted[0].language.as_deref()),
        (None, None, None, None)
    );
}

#[test]
fn director_routing_request_carries_language_and_model_backed() {
    let registry = registry_for(&[("au-1", "audio", "audio.cleanup", "audio.clean")]);
    let mut intent = intent(&["audio"], &["audio.cleanup"]);
    intent.languages = vec!["hu".into()];
    intent.model_backed = true;
    let bundle = OrchestrationDirector::new().plan(&intent, &registry, &DirectorSnapshots::default()).expect("plan");
    let decision = &bundle.bindings.iter().find(|b| b.subtask_id == "domain-step").expect("step").decision;
    // The fixture candidate is not model-eligible, so step 8 must run and block.
    assert!(matches!(decision.outcome, cfa4_workforce::RoutingOutcome::Blocked { .. }));
    assert!(decision.excluded_candidates.iter().any(|item| item.stage == cfa4_workforce::HardFilterStage::ModelEligibility));

    let english_only = registry_for(&[("au-1", "audio", "audio.cleanup", "audio.clean")]);
    let mut cand = english_only.candidates()[0].clone();
    cand.manifest.languages = vec!["en".into()];
    cand.model = ModelEligibility::Eligible { model_ref: "clean-1".into() };
    let mut registry = WorkforceRegistry::new();
    registry.insert(cand).expect("insert");
    let bundle = OrchestrationDirector::new().plan(&intent, &registry, &DirectorSnapshots::default()).expect("plan");
    let decision = &bundle.bindings.iter().find(|b| b.subtask_id == "domain-step").expect("step").decision;
    assert!(matches!(decision.outcome, cfa4_workforce::RoutingOutcome::Blocked { .. }));
    assert!(decision.excluded_candidates.iter().any(|item| item.reason_code == "WF_ROUTE_LANGUAGE"));
}

#[test]
fn vfx_and_localization_domains_join_the_editorial_step_and_stay_deterministic() {
    let registry = registry_for(&[
        ("vf-1", "vfx-3d", "vfx.pipeline.plan", "vfx.plan"),
        ("lo-1", "localization", "captions.localize.plan", "localization.plan"),
        ("ed-1", "editorial", "editorial.plan", "editorial.plan"),
    ]);
    let intent = intent(&["vfx-3d", "localization", "editorial"], &["vfx.pipeline.plan", "captions.localize.plan", "editorial.plan"]);
    let director = OrchestrationDirector::new();
    let bundle = director.plan(&intent, &registry, &DirectorSnapshots::default()).expect("plan");
    assert_eq!(bundle.classification, DelegationClass::CrossDomainWorkPlan);
    let frozen = bundle.frozen.as_ref().expect("frozen");
    let editorial = frozen.plan().subtasks.iter().find(|s| s.id == "editorial-plan").expect("editorial");
    assert!(editorial.depends_on.iter().any(|d| d == "vfx-plan"));
    assert!(editorial.depends_on.iter().any(|d| d == "localization-plan"));
    assert!(frozen.plan().subtasks.iter().all(|s| s.domain != "creative-ai-workflow"));
    let again = director.plan(&intent, &registry, &DirectorSnapshots::default()).expect("again");
    assert_eq!(bundle.graph_digest, again.graph_digest);
}
