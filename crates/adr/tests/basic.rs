use cfa4_adr::model::Severity;
use cfa4_adr::parse::parse_adr_str;
use cfa4_adr::validate::validate_one;
use std::path::Path;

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
