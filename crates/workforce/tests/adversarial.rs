//! Negative and adversarial tests for F1 contracts (AC-14, AC-21, AC-22, AC-27).

use cfa4_workforce::{
    ActorKind, Condition, FrozenWorkPlan, HumanDecision, HumanDecisionKind, WORKPLAN_KIND, WaitReason, WorkPlan, WorkPlanInstance, WorkPlanState,
    WorkforceError, WorkforceEventEnvelope, WorkforceRoleManifest,
};
use serde_json::json;

fn base_plan() -> serde_json::Value {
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
        "domains": ["media-intelligence"],
        "subtasks": [{
            "id": "ingest-analysis",
            "domain": "media-intelligence",
            "capability": "media.asset.analyze",
            "node_type": "action",
            "depends_on": [],
            "outputs": { "kind": "analysis.report" },
            "approval": "none"
        }],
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
}

fn role_toml() -> String {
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
evidence_state = "PENDING"
health = "unknown"

[resource_profile]
cpu_milli = 1000
ram_bytes = 1073741824
"#
    .to_owned()
}

#[test]
fn truncated_and_oversized_workplans_do_not_panic() {
    let err = WorkPlan::parse_json("{\"kind\":").expect_err("truncated");
    assert!(matches!(err, WorkforceError::Truncated | WorkforceError::Parse(_)));
    let huge = "x".repeat(300 * 1024);
    let err = WorkPlan::parse_json(&huge).expect_err("huge");
    assert_eq!(err.code(), "WF_TOO_LARGE");
}

#[test]
fn shell_and_python_payloads_are_rejected() {
    let mut plan = base_plan();
    plan["request"]["goal"] = json!("run bash -c id");
    let err = WorkPlan::parse_json(&plan.to_string()).expect_err("shell");
    assert_eq!(err.code(), "WF_CODE_INJECTION");

    let mut plan = base_plan();
    plan["request"]["goal"] = json!("__import__('os').system('id')");
    let err = WorkPlan::parse_json(&plan.to_string()).expect_err("python");
    assert_eq!(err.code(), "WF_CODE_INJECTION");

    let err = Condition::parse_json(r#"{"op":"eq","path":"status","value":"{{ evil }}"}"#).expect_err("tmpl");
    assert_eq!(err.code(), "WF_CODE_INJECTION");
}

#[test]
fn secret_and_media_blob_fields_are_rejected() {
    let mut plan = base_plan();
    plan["api_key"] = json!("abcd");
    let err = WorkPlan::parse_json(&plan.to_string()).expect_err("secret");
    assert!(matches!(err.code(), "WF_SECRET" | "WF_UNKNOWN_FIELD"));

    let mut plan = base_plan();
    plan["subtasks"][0]["media_blob"] = json!("AAAA");
    let err = WorkPlan::parse_json(&plan.to_string()).expect_err("blob");
    assert!(matches!(err.code(), "WF_MEDIA_BLOB" | "WF_UNKNOWN_FIELD"));
}

#[test]
fn digest_mismatch_fail_closed_on_capability_change() {
    let mut plan = WorkPlan::parse_json(&base_plan().to_string()).expect("parse");
    plan.pin_digests().expect("pin");
    plan.subtasks[0].capability = Some("media.asset.other".into());
    let err = FrozenWorkPlan::freeze(plan).expect_err("digest");
    assert_eq!(err.code(), "WF_DIGEST_MISMATCH");
}

#[test]
fn invalid_transition_and_wait_resume() {
    let mut instance = WorkPlanInstance::new("wp-doc-1".into(), 1, "corr-1".into()).expect("new");
    let err = instance.transition(WorkPlanState::Running).expect_err("skip");
    assert_eq!(err.code(), "WF_INVALID_TRANSITION");
    instance.transition(WorkPlanState::Validated).unwrap();
    instance.transition(WorkPlanState::Ready).unwrap();
    instance.transition(WorkPlanState::Running).unwrap();
    instance.wait(WaitReason::ResourceLease).unwrap();
    instance.apply_completion("evt-9", "corr-1", "cause-9", "wp-doc-1", "ingest-analysis").expect("resume");
}

#[test]
fn human_only_bypass_attempts_fail() {
    for actor in [ActorKind::Agent, ActorKind::Provider, ActorKind::Model, ActorKind::Cli, ActorKind::Mcp] {
        let decision = HumanDecision {
            actor,
            decision: HumanDecisionKind::Approved,
            decided_by: "x".into(),
            reason: "no".into(),
            decided_at: "2026-12-22T00:00:00Z".into(),
            policy_version: "p1".into(),
        };
        let err = cfa4_workforce::satisfy_human_gate(&decision).expect_err("bypass");
        assert_eq!(err.code(), "WF_HUMAN_ONLY");
    }
}

#[test]
fn registry_rejects_forbidden_authority_overlap_and_injection() {
    let mut toml = role_toml();
    toml = toml.replace("authority_scope = [\"editorial.recommend\"]", "authority_scope = [\"approve\"]");
    let err = WorkforceRoleManifest::from_toml(&toml).expect_err("authority");
    assert_eq!(err.code(), "WF_FORBIDDEN_AUTHORITY");

    let mut toml = role_toml();
    toml = toml.replace("anti_capabilities = [\"model.select\"]", "anti_capabilities = [\"editorial.plan\"]");
    let err = WorkforceRoleManifest::from_toml(&toml).expect_err("overlap");
    assert_eq!(err.code(), "WF_CAPABILITY_OVERLAP");

    let mut toml = role_toml();
    toml = toml.replace("provider_id = \"editorial-supervisor\"", "provider_id = \"bash -c\"");
    let err = WorkforceRoleManifest::from_toml(&toml).expect_err("inject");
    assert!(matches!(err.code(), "WF_CODE_INJECTION" | "WF_FIELD"));
}

#[test]
fn truncated_and_oversized_manifests_are_refused() {
    let err = WorkforceRoleManifest::from_toml("kind =").expect_err("truncated");
    assert!(matches!(err, WorkforceError::Truncated | WorkforceError::Parse(_)));
    let huge = "k".repeat(300 * 1024);
    let err = WorkforceRoleManifest::from_toml(&huge).expect_err("huge");
    assert_eq!(err.code(), "WF_TOO_LARGE");
}

#[test]
fn event_rejects_secret_payload() {
    let text = json!({
        "event_id": "0193f0a0-0000-7000-8000-000000000001",
        "event_type": "workplan.waiting",
        "event_version": 1,
        "occurred_at": "2026-12-22T03:00:00Z",
        "producer": "cfa4-workforce",
        "producer_instance": "local",
        "correlation_id": "0193f0a0-0000-7000-8000-000000000002",
        "trace_id": "wp-doc-1",
        "schema_id": "cfa4.workforce.event/v1",
        "schema_version": 1,
        "content_type": "application/json",
        "classification": "internal",
        "workplan_id": "wp-doc-1",
        "workplan_version": 1,
        "policy_version": "p1",
        "actor": "director",
        "payload": { "token": "secret-value" },
        "metadata": {}
    })
    .to_string();
    let err = WorkforceEventEnvelope::parse_json(&text).expect_err("secret");
    assert_eq!(err.code(), "WF_SECRET");
}

#[test]
fn mutation_like_corrupt_json_never_panics() {
    let samples = ["", "{", "[]", "null", "{\"kind\":1}", "{\"kind\":\"cfa4.work-plan/v1\"}"];
    for sample in samples {
        let _ = WorkPlan::parse_json(sample);
        let _ = WorkforceEventEnvelope::parse_json(sample);
        let _ = WorkforceRoleManifest::from_toml(sample);
        let _ = Condition::parse_json(sample);
    }
}
