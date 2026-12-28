//! Unit tests for the F1 workforce contracts.

use serde_json::json;

use crate::condition::Condition;
use crate::digest::idempotency_key;
use crate::error::WorkforceError;
use crate::event::WorkforceEventEnvelope;
use crate::human::{ActorKind, HumanDecision, HumanDecisionKind, reject_non_human_approval, satisfy_human_gate};
use crate::registry::WorkforceRoleManifest;
use crate::retry::{OperationType, RetryRequest, admit_retry, retry_rule};
use crate::state::{WaitReason, WorkPlanInstance, WorkPlanState};
use crate::workplan::{FrozenWorkPlan, NodeType, WORKPLAN_KIND, WorkPlan};

fn sample_plan_json() -> String {
    json!({
        "kind": WORKPLAN_KIND,
        "workplan_id": "wp-doc-1",
        "workplan_version": 1,
        "graph_version": "g1",
        "request": {
            "goal": "documentary from selected footage",
            "project_id": "proj-1",
            "project_revision": "rev-1"
        },
        "domains": ["media-intelligence", "editorial"],
        "subtasks": [
            {
                "id": "ingest-analysis",
                "domain": "media-intelligence",
                "capability": "media.asset.analyze",
                "node_type": "action",
                "depends_on": [],
                "outputs": { "kind": "analysis.report" },
                "approval": "none"
            },
            {
                "id": "review-gate",
                "domain": "editorial",
                "role": "editorial-supervisor",
                "node_type": "human_gate",
                "depends_on": ["ingest-analysis"],
                "outputs": { "kind": "review.decision" },
                "approval": "required",
                "human_only": true
            },
            {
                "id": "policy-boundary",
                "domain": "editorial",
                "capability": "policy.check",
                "node_type": "boundary",
                "depends_on": ["review-gate"],
                "outputs": { "kind": "policy.result" },
                "approval": "none"
            }
        ],
        "policy": {
            "local_only": true,
            "automatic_model_download": false,
            "project_mutation": "preview_then_apply",
            "resource_authority": "cfa4-tasks",
            "model_authority": "cfa4-ai-model-registry",
            "media_backend_authority": "cfa4-route"
        },
        "limits": {
            "max_subtasks": 32,
            "max_depth": 8,
            "max_wall_time_ms": 60000,
            "max_steps": 100,
            "max_tool_calls": 50,
            "max_output_bytes": 65536
        }
    })
    .to_string()
}

fn sample_role_toml() -> &'static str {
    r#"
kind = "cfa4.workforce-role/v1"
provider_id = "editorial-supervisor"
version = "1.0.0"
domains = ["editorial"]
capabilities = ["editorial.plan"]
anti_capabilities = ["model.select"]
authority_scope = ["editorial.recommend"]
forbidden_authority = ["approve", "human_only", "model_select", "resource_allocate", "media_backend_select"]
inputs = ["analysis.report"]
outputs = ["editorial.plan"]
durability = "durable"
latency_class = "interactive"
local_only = true
network_policy = "none"
sandbox_profile = "agent-host"
approval_policy = "human_only"
fallbacks = []
evidence_state = "PENDING"
health = "unknown"
agent_manifest_id = "assistant"

[resource_profile]
cpu_milli = 1000
ram_bytes = 1073741824
gpu = false
vram_bytes = 0
"#
}

#[test]
fn workplan_freezes_with_stable_digests() {
    let plan = WorkPlan::parse_json(&sample_plan_json()).expect("parse");
    let frozen = FrozenWorkPlan::freeze(plan).expect("freeze");
    assert_eq!(frozen.graph_digest().len(), 64);
    let again = FrozenWorkPlan::freeze(WorkPlan::parse_json(&sample_plan_json()).expect("parse")).expect("freeze");
    assert_eq!(frozen.graph_digest(), again.graph_digest());
    assert_eq!(frozen.capability_digest(), again.capability_digest());
    assert_eq!(frozen.policy_digest(), again.policy_digest());
}

#[test]
fn digest_mismatch_is_fail_closed() {
    let mut plan = WorkPlan::parse_json(&sample_plan_json()).expect("parse");
    plan.pin_digests().expect("pin");
    plan.graph_digest = Some("0".repeat(64));
    let err = FrozenWorkPlan::freeze(plan).expect_err("mismatch");
    assert_eq!(err.code(), "WF_DIGEST_MISMATCH");
}

#[test]
fn cycle_and_missing_ref_are_rejected() {
    let mut plan = WorkPlan::parse_json(&sample_plan_json()).expect("parse");
    plan.subtasks[0].depends_on = vec!["policy-boundary".to_owned()];
    let err = plan.validate().expect_err("cycle");
    assert_eq!(err.code(), "WF_CYCLE");

    let mut plan = WorkPlan::parse_json(&sample_plan_json()).expect("parse");
    plan.subtasks[1].depends_on = vec!["missing-node".to_owned()];
    let err = plan.validate().expect_err("missing");
    assert_eq!(err.code(), "WF_MISSING_REF");
}

#[test]
fn later_phase_nodes_are_gated() {
    let mut plan = WorkPlan::parse_json(&sample_plan_json()).expect("parse");
    plan.subtasks[0].node_type = NodeType::Parallel;
    let err = plan.validate().expect_err("phase");
    assert_eq!(err.code(), "WF_NODE_PHASE");
}

#[test]
fn human_gate_requires_human_only_flag() {
    let mut plan = WorkPlan::parse_json(&sample_plan_json()).expect("parse");
    plan.subtasks[1].human_only = false;
    let err = plan.validate().expect_err("human");
    assert_eq!(err.code(), "WF_HUMAN_ONLY");
}

#[test]
fn adaptive_plan_requires_template_pin() {
    let mut plan = WorkPlan::parse_json(&sample_plan_json()).expect("parse");
    plan.adaptive = true;
    let err = FrozenWorkPlan::freeze(plan).expect_err("pin");
    assert_eq!(err.code(), "WF_TEMPLATE_UNPINNED");
}

#[test]
fn idempotency_key_is_deterministic() {
    let a = idempotency_key("task-1", "ingest-analysis", &"a".repeat(64), "g1");
    let b = idempotency_key("task-1", "ingest-analysis", &"a".repeat(64), "g1");
    let c = idempotency_key("task-1", "review-gate", &"a".repeat(64), "g1");
    assert_eq!(a, b);
    assert_ne!(a, c);
}

#[test]
fn allowlisted_condition_evaluates() {
    let condition = Condition::parse_json(r#"{"op":"eq","path":"status","value":"ready"}"#).expect("parse");
    assert!(condition.evaluate(&json!({"status":"ready"})).expect("eval"));
    let nested =
        Condition::parse_json(r#"{"op":"and","args":[{"op":"exists","path":"status"},{"op":"in","path":"status","values":["ready","go"]}]}"#).expect("parse");
    assert!(nested.evaluate(&json!({"status":"ready"})).expect("eval"));
}

#[test]
fn unknown_condition_operator_is_rejected() {
    let err = Condition::parse_json(r#"{"op":"eval","path":"status","value":"x"}"#).expect_err("op");
    assert_eq!(err.code(), "WF_CONDITION_OPERATOR");
}

#[test]
fn state_machine_waiting_and_resume() {
    let mut instance = WorkPlanInstance::new("wp-doc-1".into(), 1, "corr-1".into()).expect("new");
    instance.transition(WorkPlanState::Validated).expect("validated");
    instance.transition(WorkPlanState::Ready).expect("ready");
    instance.transition(WorkPlanState::Running).expect("running");
    instance.wait(WaitReason::Approval).expect("wait");
    assert!(matches!(instance.state, WorkPlanState::Waiting { reason: WaitReason::Approval }));
    let first = instance.apply_completion("evt-1", "corr-1", "cause-1", "wp-doc-1", "review-gate").expect("resume");
    assert!(first);
    let replay = instance.apply_completion("evt-1", "corr-1", "cause-1", "wp-doc-1", "review-gate").expect("replay");
    assert!(!replay);
    let err = instance.transition(WorkPlanState::Draft).expect_err("invalid");
    assert_eq!(err.code(), "WF_INVALID_TRANSITION");
}

#[test]
fn correlation_mismatch_is_rejected() {
    let mut instance = WorkPlanInstance::new("wp-doc-1".into(), 1, "corr-1".into()).expect("new");
    instance.transition(WorkPlanState::Validated).unwrap();
    instance.transition(WorkPlanState::Ready).unwrap();
    instance.transition(WorkPlanState::Running).unwrap();
    instance.wait(WaitReason::ExternalEvent).unwrap();
    let err = instance.apply_completion("evt-2", "corr-other", "cause-1", "wp-doc-1", "review-gate").expect_err("corr");
    assert_eq!(err.code(), "WF_CORRELATION");
}

#[test]
fn retry_matrix_covers_operation_types_including_ai_job() {
    assert!(retry_rule(OperationType::ReadOnly).automatic_retry);
    assert!(retry_rule(OperationType::Deterministic).requires_idempotency);
    assert!(retry_rule(OperationType::ModelCall).requires_resource_check);
    assert!(!retry_rule(OperationType::AiJob).automatic_retry);
    assert!(!retry_rule(OperationType::ProjectMutation).automatic_retry);
    assert!(retry_rule(OperationType::ProjectMutation).preview_then_apply);
    assert!(retry_rule(OperationType::ExternalWrite).reconcile_on_timeout);
    assert!(!retry_rule(OperationType::Irreversible).automatic_retry);

    admit_retry(RetryRequest { operation: OperationType::ReadOnly, attempt: 1, has_idempotency_key: false, resource_ok: true, timed_out: false })
        .expect("readonly");

    let err =
        admit_retry(RetryRequest { operation: OperationType::Deterministic, attempt: 1, has_idempotency_key: false, resource_ok: true, timed_out: false })
            .expect_err("idem");
    assert_eq!(err.code(), "WF_IDEMPOTENCY");

    let err = admit_retry(RetryRequest { operation: OperationType::ExternalWrite, attempt: 1, has_idempotency_key: true, resource_ok: true, timed_out: true })
        .expect_err("recon");
    assert_eq!(err, WorkforceError::ReconciliationRequired);

    let err =
        admit_retry(RetryRequest { operation: OperationType::ProjectMutation, attempt: 1, has_idempotency_key: true, resource_ok: true, timed_out: false })
            .expect_err("retry");
    assert_eq!(err.code(), "WF_RETRY_FORBIDDEN");

    let err = admit_retry(RetryRequest { operation: OperationType::AiJob, attempt: 1, has_idempotency_key: true, resource_ok: true, timed_out: false })
        .expect_err("ai-job");
    assert_eq!(err.code(), "WF_RETRY_FORBIDDEN");
}

#[test]
fn human_only_cannot_be_satisfied_by_agent() {
    let decision = HumanDecision {
        actor: ActorKind::Agent,
        decision: HumanDecisionKind::Approved,
        decided_by: "agent-1".into(),
        reason: "ok".into(),
        decided_at: "2026-12-22T00:00:00Z".into(),
        policy_version: "p1".into(),
    };
    let err = satisfy_human_gate(&decision).expect_err("agent");
    assert_eq!(err.code(), "WF_HUMAN_ONLY");
    reject_non_human_approval(ActorKind::Cli).expect_err("cli");
    reject_non_human_approval(ActorKind::Mcp).expect_err("mcp");
    reject_non_human_approval(ActorKind::Automation).expect_err("auto");
    let human = HumanDecision { actor: ActorKind::Human, decided_by: "user-1".into(), ..decision };
    assert_eq!(satisfy_human_gate(&human).expect("human"), HumanDecisionKind::Approved);
}

#[test]
fn registry_parses_and_references_agent_manifest() {
    let role = WorkforceRoleManifest::from_toml(sample_role_toml()).expect("toml");
    assert_eq!(role.agent_manifest_id.as_deref(), Some("assistant"));
}

#[test]
fn event_envelope_validates() {
    let text = json!({
        "event_id": "0193f0a0-0000-7000-8000-000000000001",
        "event_type": "workplan.waiting",
        "event_version": 1,
        "occurred_at": "2026-12-22T03:00:00Z",
        "producer": "cfa4-workforce",
        "producer_instance": "local",
        "correlation_id": "0193f0a0-0000-7000-8000-000000000002",
        "causation_id": "0193f0a0-0000-7000-8000-000000000003",
        "trace_id": "wp-doc-1",
        "schema_id": "cfa4.workforce.event/v1",
        "schema_version": 1,
        "content_type": "application/json",
        "classification": "internal",
        "workplan_id": "wp-doc-1",
        "workplan_version": 1,
        "subtask_id": "review-gate",
        "policy_version": "p1",
        "actor": "director",
        "payload": { "reason": "approval" },
        "metadata": {}
    })
    .to_string();
    WorkforceEventEnvelope::parse_json(&text).expect("event");
}

#[test]
fn frozen_plan_revise_creates_new_version() {
    let frozen = FrozenWorkPlan::freeze(WorkPlan::parse_json(&sample_plan_json()).expect("parse")).expect("freeze");
    let mut next = frozen.plan().clone();
    next.workplan_version = 2;
    next.subtasks[0].capability = Some("media.asset.inspect".into());
    let revised = frozen.revise(next).expect("revise");
    assert_eq!(revised.plan().workplan_version, 2);
    assert_ne!(revised.capability_digest(), frozen.capability_digest());
    assert_eq!(frozen.plan().workplan_version, 1);
}
