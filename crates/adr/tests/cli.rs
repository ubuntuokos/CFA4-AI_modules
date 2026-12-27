use std::fs;
use std::process::Command;

fn write_adr(dir: &std::path::Path, name: &str, id: &str, category: &str, status: &str, modules: &str, plans: &str, extra: &str) {
    let content = format!(
        r#"---
id: {id}
title: "Keresés teszt {id}"
category: {category}
version: "1.0"
status: "{status}"
created: "2026-12-26"
last_reviewed: "2026-12-26"
owner: "t"
decision_maker: "t"
modules: [{modules}]
plans: [{plans}]
offline_requirement: "true"
legacy: false
approval_event_id: "evt-1"
{extra}---
body about {id}
"#
    );
    fs::write(dir.join(name), content).unwrap();
}

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_cfa4-adr"))
}

#[test]
fn index_lists_adrs() {
    let dir = tempfile::tempdir().unwrap();
    write_adr(dir.path(), "CFA4-ADR-000101-a.md", "CFA4-ADR-000101", "CORE", "ACCEPTED", "[\"tasks\"]", "[\"CFA4-FOO-001\"]", "");
    write_adr(dir.path(), "CFA4-ADR-000102-b.md", "CFA4-ADR-000102", "AI", "PROPOSED", "[]", "[]", "");

    let out = bin().arg("index").arg(dir.path()).output().unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["count"], 2);
}

#[test]
fn search_by_id_category_and_module() {
    let dir = tempfile::tempdir().unwrap();
    write_adr(dir.path(), "CFA4-ADR-000103-a.md", "CFA4-ADR-000103", "CORE", "ACCEPTED", "[\"tasks\"]", "[\"CFA4-FOO-001\"]", "");
    write_adr(dir.path(), "CFA4-ADR-000104-b.md", "CFA4-ADR-000104", "AI", "PROPOSED", "[]", "[]", "");

    let out = bin().args(["search", "tasks", dir.path().to_str().unwrap()]).output().unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["count"], 1);
    assert_eq!(v["matches"][0]["id"], "CFA4-ADR-000103");

    let out = bin().args(["search", "CFA4-ADR-000104", dir.path().to_str().unwrap()]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["count"], 1);
    assert_eq!(v["matches"][0]["id"], "CFA4-ADR-000104");
}

#[test]
fn validate_returns_blocker_exit_code_on_conflict() {
    let dir = tempfile::tempdir().unwrap();
    // POSTGRESQL-only szabály: db-engine=mysql BLOCKER.
    write_adr(dir.path(), "CFA4-ADR-000105-db.md", "CFA4-ADR-000105", "DATA", "ACCEPTED", "[]", "[]", "technologies: [\"db-engine=mysql\"]\n");

    let out = bin().arg("validate").arg(dir.path()).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let has_blocker = v["findings"].as_array().unwrap().iter().any(|f| f["rule_id"] == "R-D2-db-engine");
    assert!(has_blocker);
}
