use cfa4_adr::model::Severity;
use cfa4_adr::parse::parse_adr_str;
use cfa4_adr::validate::validate_one;

#[test]
fn parse_valid_front_matter() {
    let content = r#"---
id: CFA4-ADR-000065
title: "Teszt"
category: CORE
version: "1.0"
status: "PROPOSED"
created: "2026-12-26"
last_reviewed: "2026-12-26"
owner: "t"
decision_maker: "t"
modules: []
depends_on: []
supersedes: []
superseded_by: null
related_adrs: []
plans: []
technologies: []
scope_keys: []
security_tags: []
offline_requirement: "true"
approval_event_id: null
legacy: false
---
body
"#;
    let adr = parse_adr_str("x.md", content).unwrap();
    assert_eq!(adr.front.id.as_deref(), Some("CFA4-ADR-000065"));
    let findings = validate_one(&adr);
    // filename warning expected (x.md doesn't contain id) but no blocker
    assert!(!findings.iter().any(|f| f.result == Severity::Blocker));
}

#[test]
fn missing_required_field_is_blocker() {
    let content = r#"---
id: CFA4-ADR-000066
title: "Teszt"
---
body
"#;
    let adr = parse_adr_str("CFA4-ADR-000066-x.md", content).unwrap();
    let findings = validate_one(&adr);
    assert!(findings.iter().any(|f| f.result == Severity::Blocker));
}

#[test]
fn invalid_status_is_blocker() {
    let content = r#"---
id: CFA4-ADR-000067
title: "Teszt"
category: CORE
version: "1.0"
status: "FOO"
created: "2026-12-26"
last_reviewed: "2026-12-26"
owner: "t"
decision_maker: "t"
modules: []
depends_on: []
supersedes: []
superseded_by: null
related_adrs: []
plans: []
technologies: []
scope_keys: []
security_tags: []
offline_requirement: "true"
approval_event_id: null
legacy: false
---
body
"#;
    let adr = parse_adr_str("CFA4-ADR-000067-x.md", content).unwrap();
    let findings = validate_one(&adr);
    assert!(findings.iter().any(|f| f.rule_id == "R-A4-status"));
}

#[test]
fn unknown_module_is_warning() {
    let content = r#"---
id: CFA4-ADR-000068
title: "Teszt"
category: CORE
version: "1.0"
status: "PROPOSED"
created: "2026-12-26"
last_reviewed: "2026-12-26"
owner: "t"
decision_maker: "t"
modules: ["totally-unknown-crate"]
depends_on: []
supersedes: []
superseded_by: null
related_adrs: []
plans: []
technologies: []
scope_keys: []
security_tags: []
offline_requirement: "true"
approval_event_id: null
legacy: false
---
body
"#;
    let adr = parse_adr_str("CFA4-ADR-000068-x.md", content).unwrap();
    let findings = validate_one(&adr);
    assert!(findings.iter().any(|f| f.rule_id == "R-F4-module-ref"));
}

#[test]
fn known_module_no_warning() {
    let content = r#"---
id: CFA4-ADR-000069
title: "Teszt"
category: CORE
version: "1.0"
status: "PROPOSED"
created: "2026-12-26"
last_reviewed: "2026-12-26"
owner: "t"
decision_maker: "t"
modules: ["tasks", "store"]
depends_on: []
supersedes: []
superseded_by: null
related_adrs: []
plans: ["CFA4-FOO-001"]
technologies: []
scope_keys: []
security_tags: []
offline_requirement: "true"
approval_event_id: null
legacy: false
---
body
"#;
    let adr = parse_adr_str("CFA4-ADR-000069-x.md", content).unwrap();
    let findings = validate_one(&adr);
    assert!(!findings.iter().any(|f| f.rule_id == "R-F4-module-ref"));
    assert!(!findings.iter().any(|f| f.rule_id == "R-F4-plan-ref"));
}

#[test]
fn invalid_plan_ref_is_warning() {
    let content = r#"---
id: CFA4-ADR-000070
title: "Teszt"
category: CORE
version: "1.0"
status: "PROPOSED"
created: "2026-12-26"
last_reviewed: "2026-12-26"
owner: "t"
decision_maker: "t"
modules: []
depends_on: []
supersedes: []
superseded_by: null
related_adrs: []
plans: ["no cfa4 token here"]
technologies: []
scope_keys: []
security_tags: []
offline_requirement: "true"
approval_event_id: null
legacy: false
---
body
"#;
    let adr = parse_adr_str("CFA4-ADR-000070-x.md", content).unwrap();
    let findings = validate_one(&adr);
    assert!(findings.iter().any(|f| f.rule_id == "R-F4-plan-ref"));
}

#[test]
fn no_front_matter_errors() {
    let r = parse_adr_str("x.md", "no front matter here");
    assert!(r.is_err());
}

fn front(id: &str, status: &str, extra: &str) -> String {
    format!(
        r#"---
id: {id}
title: "Teszt"
category: CORE
version: "1.0"
status: "{status}"
created: "2026-12-26"
last_reviewed: "2026-12-26"
owner: "t"
decision_maker: "t"
offline_requirement: "true"
legacy: false
{extra}---
body
"#
    )
}

#[test]
fn accepted_without_approval_is_blocker() {
    let adr = parse_adr_str("CFA4-ADR-000071-x.md", &front("CFA4-ADR-000071", "ACCEPTED", "")).unwrap();
    let findings = cfa4_adr::validate::validate_all(&[adr]);
    assert!(findings.iter().any(|f| f.rule_id == "R-C1-approved-event" && f.result == Severity::Blocker));
}

#[test]
fn superseded_needs_both_directions() {
    let old = parse_adr_str("CFA4-ADR-000072-old.md", &front("CFA4-ADR-000072", "SUPERSEDED", "superseded_by: CFA4-ADR-000073\n")).unwrap();
    let new = parse_adr_str("CFA4-ADR-000073-new.md", &front("CFA4-ADR-000073", "ACCEPTED", "approval_event_id: evt-1\n")).unwrap();
    let findings = cfa4_adr::validate::validate_all(&[old, new]);
    assert!(findings.iter().any(|f| f.rule_id == "R-C2-superseded-link" && f.result == Severity::Blocker));

    let new2 =
        parse_adr_str("CFA4-ADR-000073-new.md", &front("CFA4-ADR-000073", "ACCEPTED", "approval_event_id: evt-1\nsupersedes: [CFA4-ADR-000072]\n")).unwrap();
    let old2 = parse_adr_str("CFA4-ADR-000072-old.md", &front("CFA4-ADR-000072", "SUPERSEDED", "superseded_by: CFA4-ADR-000073\n")).unwrap();
    let findings = cfa4_adr::validate::validate_all(&[old2, new2]);
    assert!(!findings.iter().any(|f| f.rule_id == "R-C2-superseded-link"));
}

#[test]
fn non_postgresql_db_engine_is_blocker() {
    let adr = parse_adr_str("CFA4-ADR-000074-db.md", &front("CFA4-ADR-000074", "ACCEPTED", "approval_event_id: evt-2\ntechnologies: [\"db-engine=mysql\"]\n"))
        .unwrap();
    let findings = cfa4_adr::validate::validate_all(&[adr]);
    assert!(findings.iter().any(|f| f.rule_id == "R-D2-db-engine" && f.result == Severity::Blocker));
}

#[test]
fn offline_conflict_with_cloud_dependency_is_blocker() {
    let adr =
        parse_adr_str("CFA4-ADR-000075-cloud.md", &front("CFA4-ADR-000075", "ACCEPTED", "approval_event_id: evt-3\ntechnologies: [\"cloud-required=true\"]\n"))
            .unwrap();
    let findings = cfa4_adr::validate::validate_all(&[adr]);
    assert!(findings.iter().any(|f| f.rule_id == "R-D3-offline" && f.result == Severity::Blocker));
}

#[test]
fn conflicting_accepted_scope_is_blocker() {
    let a = parse_adr_str(
        "CFA4-ADR-000076-a.md",
        &front("CFA4-ADR-000076", "ACCEPTED", "approval_event_id: evt-4\nscope_keys: [\"db-engine\"]\ntechnologies: [\"db-engine=postgresql\"]\n"),
    )
    .unwrap();
    let b = parse_adr_str(
        "CFA4-ADR-000077-b.md",
        &front("CFA4-ADR-000077", "ACCEPTED", "approval_event_id: evt-5\nscope_keys: [\"db-engine\"]\ntechnologies: [\"db-engine=sqlite\"]\n"),
    )
    .unwrap();
    let findings = cfa4_adr::validate::validate_all(&[a, b]);
    assert!(findings.iter().any(|f| f.rule_id == "R-D1-scope-conflict" && f.result == Severity::Blocker));
}

#[test]
fn depends_on_superseded_is_warning() {
    let old =
        parse_adr_str("CFA4-ADR-000078-old.md", &front("CFA4-ADR-000078", "SUPERSEDED", "superseded_by: CFA4-ADR-000079\nrequires-legacy-approval: true\n"))
            .unwrap();
    let new =
        parse_adr_str("CFA4-ADR-000079-new.md", &front("CFA4-ADR-000079", "ACCEPTED", "approval_event_id: evt-6\nsupersedes: [CFA4-ADR-000078]\n")).unwrap();
    let user =
        parse_adr_str("CFA4-ADR-000080-user.md", &front("CFA4-ADR-000080", "ACCEPTED", "approval_event_id: evt-7\ndepends_on: [CFA4-ADR-000078]\n")).unwrap();
    let findings = cfa4_adr::validate::validate_all(&[old, new, user]);
    assert!(findings.iter().any(|f| f.rule_id == "R-D5-superseded-dep" && f.result == Severity::Warning));
}
