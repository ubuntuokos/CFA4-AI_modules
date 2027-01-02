// SPDX-License-Identifier: GPL-3.0-or-later
//! Validation report and condition evaluation (plan `CFA4-ORCHESTRATION-WORKFORCE-001` 16A.4):
//! incomplete, contradicting, malformed and oversized input must never pass.

use cfa4_workforce::{
    AdmissionDecision, CompletionEvent, ComputePath, Condition, DirectorIntent, DirectorPlanBundle, DirectorPorts, DirectorRunState, DirectorSnapshots,
    EvidenceState, Executor, ExecutorKind, FrozenWorkPlan, Health, MAX_REPORT_BYTES, MockAiJobDelegationPort, MockHumanApprovalPort, MockTaskDelegationPort,
    ModelEligibility, NodeType, OrchestrationDirector, OutputContract, PLATFORM_TARGET, PlatformSnapshot, QualityProfile, ResourceProfile, ResumeOutcome,
    RoutingCandidate, RoutingMode, RuntimeSnapshot, SecuritySnapshot, SkillState, SoftMetrics, SubtaskState, ValidationReport, ValidationVerdict, WaitReason,
    WorkPlanState, WorkforceRegistry, WorkforceRoleManifest,
};
use serde_json::{Value, json};

const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn check(id: &str, kind: &str, name: &str, verdict: &str) -> Value {
    json!({
        "id": id, "type": "technical", "mandatory": true, "verdict": verdict, "evidence": "00:00:01:00",
        "executor": { "kind": kind, "name": name, "version": "1" }
    })
}

fn report(verdict: &str, checks: Vec<Value>) -> Vec<u8> {
    json!({
        "schema": "cfa4.validation-report/v1",
        "output": { "asset": "out/export.mov", "sha256": SHA },
        "checks": checks,
        "unchecked": ["loudness"],
        "verdict": verdict
    })
    .to_string()
    .into_bytes()
}

fn parse(bytes: &[u8]) -> ValidationReport {
    ValidationReport::parse_json(bytes).expect("report")
}

#[test]
fn a_complete_report_passes() {
    let parsed = parse(&report("PASS", vec![check("codec", "engine", "qc", "PASS")]));
    assert_eq!(parsed.assess(None).verdict, ValidationVerdict::Pass);
}

#[test]
fn incomplete_and_malformed_reports_are_refused() {
    let without_verdict = json!({ "schema": "cfa4.validation-report/v1", "output": { "asset": "a", "sha256": SHA }, "checks": [] }).to_string();
    assert!(ValidationReport::parse_json(without_verdict.as_bytes()).is_err());
    assert!(ValidationReport::parse_json(&report("PASS", Vec::new())).is_err());
    assert!(ValidationReport::parse_json(b"{ not json").is_err());
    let unknown = String::from_utf8(report("PASS", vec![check("a", "engine", "qc", "PASS")])).expect("utf8").replacen('{', "{\"extra\":1,", 1);
    assert!(ValidationReport::parse_json(unknown.as_bytes()).is_err());
    assert!(ValidationReport::parse_json(&vec![b' '; MAX_REPORT_BYTES + 1]).is_err());
}

#[test]
fn a_declared_verdict_must_follow_from_the_checks() {
    assert!(ValidationReport::parse_json(&report("PASS", vec![check("codec", "engine", "qc", "FAIL")])).is_err());
    assert!(ValidationReport::parse_json(&report("PASS", vec![check("codec", "engine", "qc", "SKIP")])).is_err());
}

#[test]
fn a_mandatory_skip_and_disagreeing_checkers_go_to_a_person() {
    let skipped = parse(&report("ASK", vec![check("codec", "engine", "qc", "SKIP"), check("size", "engine", "qc", "PASS")]));
    assert_eq!(skipped.verdict, ValidationVerdict::Ask);
    let split = parse(&report("ASK", vec![check("codec", "engine", "qc", "PASS"), check("codec", "engine", "other", "FAIL")]));
    assert_eq!(split.assess(None).verdict, ValidationVerdict::Ask);
}

#[test]
fn a_model_cannot_certify_its_own_result_or_pass_without_evidence() {
    let producer = Executor { kind: ExecutorKind::Model, name: "m1".into(), version: "2".into() };
    let own = parse(&report("PASS", vec![check("speech", "model", "m1", "PASS")]));
    let assessed = own.assess(Some(&producer));
    assert_eq!(assessed.verdict, ValidationVerdict::Ask);
    assert_eq!(assessed.unverified, vec!["speech".to_owned()]);
    assert_eq!(own.assess(None).verdict, ValidationVerdict::Pass);

    let mut bare = check("speech", "model", "m2", "PASS");
    bare.as_object_mut().expect("object").remove("evidence");
    assert_eq!(parse(&report("PASS", vec![bare])).assess(Some(&producer)).verdict, ValidationVerdict::Ask);
    // a failure found by the producer itself is still a failure
    assert_eq!(parse(&report("FAIL", vec![check("speech", "model", "m1", "FAIL")])).assess(Some(&producer)).verdict, ValidationVerdict::Fail);
}

// --- the Director ---

fn registry() -> WorkforceRegistry {
    let manifest = WorkforceRoleManifest {
        kind: "cfa4.workforce-role/v1".into(),
        provider_id: "au-1".into(),
        version: "1.0.0".into(),
        domains: vec!["audio".into()],
        capabilities: vec!["audio.cleanup".into(), "policy.check".into()],
        languages: vec![],
        anti_capabilities: vec!["model.select".into()],
        authority_scope: vec!["editorial.recommend".into()],
        forbidden_authority: vec!["approve".into(), "human_only".into(), "model_select".into(), "resource_allocate".into(), "media_backend_select".into()],
        inputs: vec!["analysis.report".into()],
        outputs: vec!["audio.clean".into(), "policy.result".into()],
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
    };
    let mut registry = WorkforceRegistry::new();
    registry
        .insert(RoutingCandidate {
            candidate_id: "au-1".into(),
            manifest,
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
            metrics: SoftMetrics { latency_ms: 20, performance_milli: 900, success_rate_milli: 900, load_milli: 100 },
            quality: QualityProfile { precision_milli: 1000, resolution: 1080, quality_milli: 1000, model_tier: 3 },
            compute_path: ComputePath::Native,
        })
        .expect("insert");
    registry
}

/// `domain-step` → condition "verdict is FAIL" → a gate only the failing branch reaches.
fn conditional_plan() -> DirectorPlanBundle {
    let intent = DirectorIntent {
        goal: "clean the audio".into(),
        project_id: "proj-1".into(),
        project_revision: "rev-1".into(),
        workspace_id: "ws-1".into(),
        parent_task_id: "task-1".into(),
        correlation_id: "corr-1".into(),
        requested_domains: vec!["audio".into()],
        requested_capabilities: vec!["audio.cleanup".into()],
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
    };
    let mut bundle = OrchestrationDirector::new().plan(&intent, &registry(), &DirectorSnapshots::default()).expect("plan");
    let mut plan = bundle.frozen.as_ref().expect("frozen").plan().clone();
    let base = plan.subtasks.iter().find(|s| s.id == "domain-step").expect("step").clone();
    let mut condition = base.clone();
    condition.id = "failed".into();
    condition.node_type = NodeType::Condition;
    condition.depends_on = vec!["domain-step".into()];
    condition.condition = Some(Condition::parse_json(r#"{"op":"eq","path":"verdict","value":"FAIL"}"#).expect("condition"));
    condition.idempotency_key = None;
    let mut gate = base;
    gate.id = "decide".into();
    gate.node_type = NodeType::HumanGate;
    gate.human_only = true;
    gate.depends_on = vec!["failed".into()];
    gate.idempotency_key = None;
    plan.subtasks.push(condition);
    plan.subtasks.push(gate);
    plan.pin_digests().expect("digests");
    bundle.graph_digest = plan.graph_digest.clone();
    bundle.frozen = Some(FrozenWorkPlan::freeze(plan).expect("freeze"));
    bundle
}

fn dispatch(bundle: &DirectorPlanBundle, run: DirectorRunState) -> DirectorRunState {
    let mut tasks = MockTaskDelegationPort::default();
    let mut ai = MockAiJobDelegationPort::default();
    let mut human = MockHumanApprovalPort::default();
    OrchestrationDirector::new()
        .dispatch_ready_steps(run, bundle, &mut DirectorPorts { tasks: &mut tasks, ai_jobs: &mut ai, human: &mut human })
        .expect("dispatch")
        .state
}

/// A run whose first step has finished and delivered the file with digest `SHA`.
fn produced(bundle: &DirectorPlanBundle) -> DirectorRunState {
    let director = OrchestrationDirector::new();
    let run = dispatch(bundle, director.start_run(bundle, "corr-1").expect("run"));
    let frozen = bundle.frozen.as_ref().expect("frozen");
    let event = CompletionEvent {
        event_id: "evt-1".into(),
        correlation_id: "corr-1".into(),
        causation_id: "cause-1".into(),
        workplan_id: frozen.plan().workplan_id.clone(),
        subtask_id: "domain-step".into(),
        graph_digest: frozen.graph_digest().to_owned(),
        succeeded: true,
        timed_out: false,
        evidence_refs: vec![format!("sha256:{SHA}")],
    };
    match director.handle_completion(run, bundle, &event).expect("complete") {
        ResumeOutcome::Resumed { state, .. } => state,
        other => panic!("expected resume, got {other:?}"),
    }
}

fn run_with(bundle: &DirectorPlanBundle, report: &[u8]) -> DirectorRunState {
    let run = OrchestrationDirector::new().record_validation(produced(bundle), bundle, "domain-step", report, None).expect("record");
    dispatch(bundle, run)
}

#[test]
fn a_passing_report_skips_the_failure_branch_and_the_run_succeeds() {
    let bundle = conditional_plan();
    let run = run_with(&bundle, &report("PASS", vec![check("codec", "engine", "qc", "PASS")]));
    assert_eq!(run.subtasks.get("failed"), Some(&SubtaskState::Skipped));
    assert_eq!(run.subtasks.get("decide"), Some(&SubtaskState::Skipped));
    assert_eq!(run.instance.state, WorkPlanState::Succeeded);
}

#[test]
fn a_failing_report_takes_the_branch() {
    let bundle = conditional_plan();
    let run = run_with(&bundle, &report("FAIL", vec![check("codec", "engine", "qc", "FAIL")]));
    assert_eq!(run.subtasks.get("failed"), Some(&SubtaskState::Succeeded));
    assert_eq!(run.subtasks.get("decide"), Some(&SubtaskState::Waiting { reason: WaitReason::Approval }));
}

#[test]
fn a_missing_or_open_verdict_waits_for_a_person() {
    let bundle = conditional_plan();
    let missing = dispatch(&bundle, produced(&bundle));
    let open = run_with(&bundle, &report("ASK", vec![check("codec", "engine", "qc", "SKIP")]));
    for run in [missing, open] {
        assert_eq!(run.subtasks.get("failed"), Some(&SubtaskState::Waiting { reason: WaitReason::UserInput }));
        assert_eq!(run.subtasks.get("decide"), Some(&SubtaskState::Pending));
        assert!(matches!(run.instance.state, WorkPlanState::Waiting { .. }));
    }
}

#[test]
fn a_report_about_another_file_is_refused() {
    let bundle = conditional_plan();
    let other = String::from_utf8(report("PASS", vec![check("codec", "engine", "qc", "PASS")])).expect("utf8").replace(SHA, &"f".repeat(64));
    assert!(OrchestrationDirector::new().record_validation(produced(&bundle), &bundle, "domain-step", other.as_bytes(), None).is_err());
}
