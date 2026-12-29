//! `skill.state` (P-O1, 11.4): the projection and its fail-closed cases.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use cfa4_skills::state::{SKILLQA_STATES, SkillState, StateView, skill_state};
use serde_json::{Value, json};

const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const RID: &str = "r20261225T000000Z-abcdef";

fn lines(entries: &[Value]) -> String {
    entries.iter().map(|e| format!("{e}\n")).collect()
}

fn skill(root: &Path, states: &[Value]) -> PathBuf {
    let d = root.join(ID);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("manifest.json"), "{}").unwrap();
    std::fs::write(d.join("state.jsonl"), lines(states)).unwrap();
    d
}

fn activated(gate: &str) -> Vec<Value> {
    vec![
        json!({"state": "imported", "actor_kind": "os_user"}),
        json!({"state": "approved", "gate": gate, "actor_kind": "agent"}),
        json!({"state": "active", "actor_kind": "os_user"}),
    ]
}

fn report(dir: &Path, id: &str, gate: &str) {
    let mut r = json!({"schema": "cfa4.skillqa.report/1", "report_id": RID, "input_sha256": id, "findings": [], "incomplete": false, "gate": gate});
    for k in ["origin", "created_at", "policy_version", "rules_version", "scanner", "coverage", "mandatory_checks", "review", "harness", "state", "notes"] {
        r[k] = Value::Null;
    }
    std::fs::create_dir_all(dir.join("reports")).unwrap();
    std::fs::write(dir.join("reports").join(format!("{RID}.json")), r.to_string()).unwrap();
}

fn view(states: &[Value]) -> StateView {
    let t = tempfile::tempdir().unwrap();
    report(&skill(t.path(), states), ID, "PASS");
    skill_state(t.path(), ID).unwrap()
}

#[test]
fn only_a_persons_clean_activation_is_accepted() {
    for gate in ["PASS", "WARN"] {
        let v = view(&activated(gate));
        assert_eq!((v.state, v.skillqa_state, v.problem), (SkillState::Accepted, Some("active"), None), "{gate}");
    }
    // informational entries after the activation do not move the state
    let mut s = activated("PASS");
    s.push(json!({"state": "validated"}));
    assert_eq!(view(&s).state, SkillState::Accepted);

    for gate in ["REVIEW", "BLOCK"] {
        assert_eq!(view(&activated(gate)).state, SkillState::Quarantined, "{gate}");
    }
    let mut overridden = activated("PASS");
    overridden[2]["override_reason"] = "because".into();
    let mut by_agent = activated("PASS");
    by_agent[2]["actor_kind"] = "agent".into();
    let no_gate = vec![json!({"state": "active", "actor_kind": "os_user"})];
    for s in [overridden, by_agent, no_gate] {
        assert_eq!(view(&s).state, SkillState::Quarantined, "{s:?}");
    }
}

#[test]
fn every_other_state_is_quarantined() {
    for state in SKILLQA_STATES.iter().filter(|s| **s != "active") {
        let v = view(&[json!({"state": state, "gate": "PASS", "actor_kind": "os_user"})]);
        assert_eq!((v.state, v.skillqa_state), (SkillState::Quarantined, Some(*state)));
    }
    let mut s = activated("PASS");
    s.push(json!({"state": "disabled"}));
    assert_eq!(view(&s).state, SkillState::Quarantined);
}

#[test]
fn a_reviewers_reject_is_rejected() {
    let t = tempfile::tempdir().unwrap();
    let d = skill(t.path(), &activated("PASS"));
    report(&d, ID, "PASS");
    let review = |v: &str| json!({"input_sha256": ID, "verdict": v});
    std::fs::write(d.join("reviews.jsonl"), lines(&[review("APPROVE"), review("REJECT")])).unwrap();
    assert_eq!(skill_state(t.path(), ID).unwrap().state, SkillState::Rejected);
    std::fs::write(d.join("reviews.jsonl"), lines(&[review("REJECT"), review("APPROVE")])).unwrap();
    assert_eq!(skill_state(t.path(), ID).unwrap().state, SkillState::Accepted);
}

#[test]
fn unreadable_or_unknown_fails_closed() {
    let t = tempfile::tempdir().unwrap();
    let v = skill_state(t.path(), ID).unwrap();
    assert_eq!((v.state, v.problem), (SkillState::Quarantined, Some("SKILL_NOT_FOUND")));
    for bad in ["", "0123456789", "../../etc", &ID.to_uppercase()] {
        assert_eq!(skill_state(t.path(), bad).unwrap_err().code(), "SKILL_INVALID_ID", "{bad}");
    }

    let d = skill(t.path(), &activated("PASS"));
    let broken = lines(&activated("PASS")) + "{\"state\":\"quaran";
    std::fs::write(d.join("state.jsonl"), broken).unwrap();
    assert_eq!(skill_state(t.path(), ID).unwrap().problem, Some("SKILL_REGISTRY_INVALID"));

    let mut newer = activated("PASS");
    newer.push(json!({"state": "revoked"}));
    let v = view(&newer);
    assert_eq!((v.state, v.problem), (SkillState::Quarantined, Some("SKILL_STATE_UNKNOWN")));
    assert_eq!(view(&[]).problem, Some("SKILL_STATE_UNKNOWN"));
}

#[test]
fn an_activation_without_a_report_is_not_accepted() {
    let t = tempfile::tempdir().unwrap();
    skill(t.path(), &activated("PASS"));
    let v = skill_state(t.path(), ID).unwrap();
    assert_eq!((v.state, v.report_id, v.problem), (SkillState::Quarantined, None, Some("SKILL_REPORT_MISSING")));
}

#[test]
fn the_newest_report_must_agree() {
    let t = tempfile::tempdir().unwrap();
    let d = skill(t.path(), &activated("PASS"));
    report(&d, ID, "PASS");
    let v = skill_state(t.path(), ID).unwrap();
    assert_eq!((v.state, v.report_id.as_deref()), (SkillState::Accepted, Some(RID)));

    report(&d, ID, "BLOCK");
    assert_eq!(skill_state(t.path(), ID).unwrap().state, SkillState::Quarantined);

    report(&d, &"f".repeat(64), "PASS");
    let v = skill_state(t.path(), ID).unwrap();
    assert_eq!((v.state, v.report_id, v.problem), (SkillState::Quarantined, None, Some("SKILL_REPORT_INVALID")));
}

#[test]
fn the_schemas_name_the_same_states() {
    let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap();
    let state = parse(include_str!("../../../docs/development/skillevaluator/schemas/cfa4.skillqa.state.v1.schema.json"));
    let report = parse(include_str!("../../../docs/development/skillevaluator/schemas/cfa4.skillqa.report.v1.schema.json"));
    let mut expected: Vec<Value> = SKILLQA_STATES.iter().map(|s| json!(s)).collect();
    assert_eq!(report["properties"]["state"]["enum"], Value::Array(expected.clone()));
    expected.push(Value::Null);
    assert_eq!(state["properties"]["skillqa_state"]["enum"], Value::Array(expected));

    let out = view(&activated("PASS")).to_json();
    assert_eq!(out["state"], "ACCEPTED");
    let keys: Vec<&String> = out.as_object().unwrap().keys().collect();
    assert_eq!(keys.len(), state["required"].as_array().unwrap().len());
    assert!(keys.iter().all(|k| state["properties"].get(k.as_str()).is_some()));
}
