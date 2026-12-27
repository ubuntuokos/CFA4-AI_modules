//! Strukturális ellenőrzések.

use crate::model::{Adr, Finding, Severity};
use std::collections::HashSet;

fn id_of(adr: &Adr) -> Option<String> {
    adr.front.id.clone()
}

fn mk(check_id: &str, adr_id: Option<String>, result: Severity, rule_id: &str, message: String, evidence: String) -> Finding {
    Finding { check_id: check_id.to_string(), adr_id, result, rule_id: rule_id.to_string(), message, evidence }
}

/// Egyetlen ADR strukturális ellenőrzése (egyediség nélkül).
pub fn validate_one(adr: &Adr) -> Vec<Finding> {
    let mut findings = Vec::new();
    let adr_id = id_of(adr);
    let ev = adr.path.clone();

    // V-01: id jelenléte
    match &adr.front.id {
        None => {
            findings.push(mk("ADR-STRUCT-001", adr_id.clone(), Severity::Blocker, "R-A1-required-fields", "Hiányzik a kötelező 'id' mező.".into(), ev.clone()));
        }
        Some(id) => {
            if !id.starts_with("CFA4-ADR-") || id.len() != "CFA4-ADR-".len() + 6 {
                findings.push(mk(
                    "ADR-STRUCT-002",
                    adr_id.clone(),
                    Severity::Blocker,
                    "R-A2-id-format",
                    format!("Érvénytelen azonosító formátum: '{}'.", id),
                    ev.clone(),
                ));
            } else if !id["CFA4-ADR-".len()..].chars().all(|c| c.is_ascii_digit()) {
                findings.push(mk(
                    "ADR-STRUCT-002",
                    adr_id.clone(),
                    Severity::Blocker,
                    "R-A2-id-format",
                    format!("Az azonosító nem numerikus: '{}'.", id),
                    ev.clone(),
                ));
            }
        }
    }

    // V-02: title
    if adr.front.title.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
        findings.push(mk("ADR-STRUCT-003", adr_id.clone(), Severity::Blocker, "R-A1-required-fields", "Hiányzik vagy üres a 'title' mező.".into(), ev.clone()));
    }

    // V-03: category
    match &adr.front.category {
        None => {
            findings.push(mk("ADR-STRUCT-004", adr_id.clone(), Severity::Blocker, "R-A1-required-fields", "Hiányzik a 'category' mező.".into(), ev.clone()));
        }
        Some(c) => {
            if !crate::model::is_valid_category(c) {
                findings.push(mk("ADR-STRUCT-005", adr_id.clone(), Severity::Blocker, "R-A3-category", format!("Ismeretlen kategória: '{}'.", c), ev.clone()));
            }
        }
    }

    // V-04: version
    if adr.front.version.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
        findings.push(mk(
            "ADR-STRUCT-006",
            adr_id.clone(),
            Severity::Blocker,
            "R-A1-required-fields",
            "Hiányzik vagy üres a 'version' mező.".into(),
            ev.clone(),
        ));
    }

    // V-05: status
    match &adr.front.status {
        None => {
            findings.push(mk("ADR-STRUCT-007", adr_id.clone(), Severity::Blocker, "R-A1-required-fields", "Hiányzik a 'status' mező.".into(), ev.clone()));
        }
        Some(s) => {
            if !crate::model::Status::is_valid(s) {
                findings.push(mk("ADR-STRUCT-008", adr_id.clone(), Severity::Blocker, "R-A4-status", format!("Ismeretlen státusz: '{}'.", s), ev.clone()));
            }
        }
    }

    // V-06: created, last_reviewed
    if adr.front.created.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
        findings.push(mk(
            "ADR-STRUCT-009",
            adr_id.clone(),
            Severity::Blocker,
            "R-A1-required-fields",
            "Hiányzik vagy üres a 'created' mező.".into(),
            ev.clone(),
        ));
    }
    if adr.front.last_reviewed.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
        findings.push(mk(
            "ADR-STRUCT-010",
            adr_id.clone(),
            Severity::Blocker,
            "R-A1-required-fields",
            "Hiányzik vagy üres a 'last_reviewed' mező.".into(),
            ev.clone(),
        ));
    }

    // V-07: owner, decision_maker
    if adr.front.owner.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
        findings.push(mk(
            "ADR-STRUCT-011",
            adr_id.clone(),
            Severity::Blocker,
            "R-A1-required-fields",
            "Hiányzik vagy üres az 'owner' mező.".into(),
            ev.clone(),
        ));
    }
    if adr.front.decision_maker.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
        findings.push(mk(
            "ADR-STRUCT-012",
            adr_id.clone(),
            Severity::Blocker,
            "R-A1-required-fields",
            "Hiányzik vagy üres a 'decision_maker' mező.".into(),
            ev.clone(),
        ));
    }

    // V-08: offline_requirement
    if adr.front.offline_requirement.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
        findings.push(mk(
            "ADR-STRUCT-013",
            adr_id.clone(),
            Severity::Blocker,
            "R-A1-required-fields",
            "Hiányzik vagy üres az 'offline_requirement' mező.".into(),
            ev.clone(),
        ));
    }

    // V-09: legacy extra fields
    if adr.front.legacy {
        for f in ["legacy_status_text", "source_repo", "source_path", "content_hash"] {
            let present = match f {
                "legacy_status_text" => adr.front.legacy_status_text.is_some(),
                "source_repo" => adr.front.source_repo.is_some(),
                "source_path" => adr.front.source_path.is_some(),
                "content_hash" => adr.front.content_hash.is_some(),
                _ => false,
            };
            if !present {
                findings.push(mk(
                    "ADR-STRUCT-014",
                    adr_id.clone(),
                    Severity::Warning,
                    "R-A5-legacy-fields",
                    format!("Migrált ADR: hiányzik a '{}' mező.", f),
                    ev.clone(),
                ));
            }
        }
        // content_hash format
        if let Some(h) = &adr.front.content_hash
            && !h.starts_with("sha256:")
        {
            findings.push(mk(
                "ADR-STRUCT-015",
                adr_id.clone(),
                Severity::Warning,
                "R-A6-content-hash",
                format!("Érvénytelen content_hash formátum: '{}'.", h),
                ev.clone(),
            ));
        }
    } else {
        // non-legacy: legacy extra fields should be absent; if present, warning
        if adr.front.legacy_status_text.is_some() || adr.front.source_repo.is_some() || adr.front.source_path.is_some() || adr.front.content_hash.is_some() {
            findings.push(mk(
                "ADR-STRUCT-016",
                adr_id.clone(),
                Severity::Warning,
                "R-A7-legacy-flag",
                "Nem migrált ADR, de legacy mezők vannak kitöltve.".into(),
                ev.clone(),
            ));
        }
    }

    // V-10: filename contains id
    if let Some(id) = &adr.front.id {
        let fname = std::path::Path::new(&adr.path).file_name().and_then(|s| s.to_str()).unwrap_or("");
        if !fname.contains(id) {
            findings.push(mk(
                "ADR-STRUCT-017",
                adr_id.clone(),
                Severity::Warning,
                "R-A8-filename",
                format!("A fájlnév nem tartalmazza az azonosítót: '{}'.", id),
                ev.clone(),
            ));
        }
    }

    // V-11/V-12 (F4): modul- és tervhivatkozások ellenőrzése (csak új, nem legacy ADR-ekre).
    if !adr.front.legacy {
        for m in &adr.front.modules {
            if !crate::model::is_known_module(m) {
                findings.push(mk(
                    "ADR-STRUCT-030",
                    adr_id.clone(),
                    Severity::Warning,
                    "R-F4-module-ref",
                    format!("Ismeretlen modulhivatkozás: '{}'.", m),
                    ev.clone(),
                ));
            }
        }
        for p in &adr.front.plans {
            if !crate::model::is_plan_ref_like(p) {
                findings.push(mk(
                    "ADR-STRUCT-031",
                    adr_id.clone(),
                    Severity::Warning,
                    "R-F4-plan-ref",
                    format!("Érvénytelen tervhivatkozás: '{}'.", p),
                    ev.clone(),
                ));
            }
        }
    }

    // If no blockers/warnings for this ADR, add a PASS finding?
    // We'll let the caller add a PASS summary if empty. But for per-file clarity, add PASS if nothing.
    if findings.is_empty() {
        findings.push(mk("ADR-STRUCT-000", adr_id.clone(), Severity::Pass, "R-ALL", "Strukturális ellenőrzés sikeres.".into(), ev.clone()));
    }

    findings
}

/// Több ADR együttes ellenőrzése (egyediség stb.).
#[allow(clippy::collapsible_if)]
pub fn validate_all(adrs: &[Adr]) -> Vec<Finding> {
    let mut findings = Vec::new();
    // per-file
    for a in adrs {
        findings.extend(validate_one(a));
    }
    // uniqueness of id
    let mut seen: HashSet<String> = HashSet::new();
    for a in adrs {
        if let Some(id) = &a.front.id
            && !seen.insert(id.clone())
        {
            findings.push(mk(
                "ADR-STRUCT-020",
                Some(id.clone()),
                Severity::Blocker,
                "R-A9-unique-id",
                format!("Duplikált azonosító: '{}'.", id),
                a.path.clone(),
            ));
        }
    }
    // superseded_by consistency: if superseded_by set, that adr should list this in supersedes? (warning)
    // Check symmetric: for each adr with superseded_by X, X should exist in set
    let ids: HashSet<String> = adrs.iter().filter_map(|a| a.front.id.clone()).collect();
    for a in adrs {
        if let Some(sb) = &a.front.superseded_by {
            if !ids.contains(sb) {
                findings.push(mk(
                    "ADR-STRUCT-021",
                    a.front.id.clone(),
                    Severity::Warning,
                    "R-A10-superseded-ref",
                    format!("'superseded_by' hivatkozás nem létező ADR-re: '{}'.", sb),
                    a.path.clone(),
                ));
            }
        }
        for dep in &a.front.depends_on {
            if !ids.contains(dep) {
                findings.push(mk(
                    "ADR-STRUCT-022",
                    a.front.id.clone(),
                    Severity::Warning,
                    "R-A11-depends-ref",
                    format!("'depends_on' hivatkozás nem létező ADR-re: '{}'.", dep),
                    a.path.clone(),
                ));
            }
        }
        for ra in &a.front.related_adrs {
            if !ids.contains(ra) {
                findings.push(mk(
                    "ADR-STRUCT-023",
                    a.front.id.clone(),
                    Severity::Warning,
                    "R-A12-related-ref",
                    format!("'related_adrs' hivatkozás nem létező ADR-re: '{}'.", ra),
                    a.path.clone(),
                ));
            }
        }
        for sup in &a.front.supersedes {
            if !ids.contains(sup) {
                findings.push(mk(
                    "ADR-STRUCT-024",
                    a.front.id.clone(),
                    Severity::Warning,
                    "R-A13-supersedes-ref",
                    format!("'supersedes' hivatkozás nem létező ADR-re: '{}'.", sup),
                    a.path.clone(),
                ));
            }
        }
    }
    findings
}
