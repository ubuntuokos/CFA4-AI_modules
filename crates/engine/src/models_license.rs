//! The licence commands of the model manager (CFA4-NVIDIA-BUILD-MODEL-MANAGER-001 plan 1.7, 6h, E5a).
//!
//! Accepting unclear terms is a human decision (R5.12): `models.license.accept` and
//! `models.license.revoke` are `human_only`, so only the GUI's own user-gesture path
//! (`Session::execute_human`) runs them; the CLI, the MCP and the control channel refuse them.
//! `models.license.status` only reads. A licence still warns and asks, it never blocks (D2), and
//! nothing here downloads or runs a model.
//!
//! `models.license.pending` (plan 6j, E5e) lists the records `models.download` and `models.import` refused for want of an
//! acceptance, so the user can read and accept them in the GUI. The list lives in memory only.

use std::sync::{Arc, Mutex, MutexGuard};

use cfa4_ai_models::{ModelRecord, Scope, acceptance::weight_hash};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::{EngineError, Result, Session};

/// The most refused downloads kept for the user to decide on.
const MAX_PENDING: usize = 100;
/// A project reference longer than this is not remembered.
const MAX_PROJECT_REF: usize = 4096;

/// A download refused until the user accepts the licence: the caller's own record and scope.
#[derive(Debug, Clone)]
pub struct PendingLicense {
    record: ModelRecord,
    project: Option<String>,
}

/// The refused requests of this session; a background job (`models.import`) adds to it too.
pub type PendingList = Arc<Mutex<Vec<PendingLicense>>>;

fn lock(list: &PendingList) -> MutexGuard<'_, Vec<PendingLicense>> {
    list.lock().unwrap_or_else(|e| e.into_inner())
}

/// Notes a refused download or import. The oldest entry goes when the list is full.
pub(crate) fn remember(list: &PendingList, rec: &ModelRecord, project: Option<&str>) {
    let Some(hash) = weight_hash(rec) else { return };
    if project.is_some_and(|p| p.len() > MAX_PROJECT_REF) {
        return;
    }
    let mut pending = lock(list);
    pending.retain(|e| !(e.record.id == rec.id && weight_hash(&e.record).as_ref() == Some(&hash) && e.project.as_deref() == project));
    while pending.len() >= MAX_PENDING {
        pending.remove(0);
    }
    pending.push(PendingLicense { record: rec.clone(), project: project.map(str::to_owned) });
}

/// The refused downloads that still wait for the user.
fn pending(s: &mut Session, _p: &Value) -> Result<Value> {
    let accepted = &s.prefs.model_acceptances;
    let mut pending = lock(&s.license_pending);
    pending.retain(|e| accepted.needs_acceptance(&e.record, e.project.as_deref()));
    let entries: Vec<Value> = pending
        .iter()
        .map(|e| {
            let warnings: Vec<String> = e.record.license.warnings().iter().map(|w| format!("{w:?}")).collect();
            json!({
                "record": e.record,
                "project": e.project,
                "warnings": warnings,
                "weightSha256": weight_hash(&e.record).map(|h| h.as_str().to_owned()),
            })
        })
        .collect();
    Ok(json!({"entries": entries}))
}

fn record(p: &Value, cmd: &str) -> Result<ModelRecord> {
    let rec: ModelRecord =
        serde_json::from_value(p.get("record").cloned().ok_or_else(|| bad(cmd, "`record` is required"))?).map_err(|e| bad(cmd, e.to_string()))?;
    rec.validate().map_err(|e| bad(cmd, e.to_string()))?;
    Ok(rec)
}

fn scope(p: &Value) -> Scope {
    str_p(p, "project").map_or(Scope::Everywhere, |r| Scope::Project(r.to_owned()))
}

fn scope_json(s: &Scope) -> Value {
    match s {
        Scope::Everywhere => json!("everywhere"),
        Scope::Project(r) => json!({"project": r}),
    }
}

/// What the licence says and what the user has accepted for this model and weights hash.
fn status(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.license.status";
    let rec = record(p, C)?;
    let project = str_p(p, "project");
    let hash = weight_hash(&rec).map(|h| h.as_str().to_owned());
    let scopes: Vec<Value> = s
        .prefs
        .model_acceptances
        .iter()
        .filter(|(m, h, _, _)| *m == rec.id.as_str() && Some(*h) == hash.as_deref())
        .map(|(_, _, sc, a)| json!({"scope": scope_json(sc), "acceptedAt": a.accepted_at}))
        .collect();
    let warnings: Vec<String> = rec.license.warnings().iter().map(|w| format!("{w:?}")).collect();
    Ok(json!({
        "model": rec.id.as_str(),
        "weightSha256": hash,
        "warnings": warnings,
        "needsAcceptance": s.prefs.model_acceptances.needs_acceptance(&rec, project),
        "accepted": s.prefs.model_acceptances.is_accepted(&rec, project),
        "acceptances": scopes,
    }))
}

/// Records the user's acceptance of the model's unclear terms (`human_only`).
fn accept(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.license.accept";
    let rec = record(p, C)?;
    let warnings = rec.license.warnings();
    // A built-in package is accepted once even when its licence is clear (MM plan D2, 16.2).
    let builtin = crate::models_builtin::is_builtin(&rec);
    if warnings.is_empty() && !builtin {
        return Err(bad(C, "the licence has no warning: there is nothing to accept"));
    }
    let text = warnings.iter().map(|w| format!("{w:?}")).collect::<Vec<_>>().join(", ");
    let sc = scope(p);
    let note = if warnings.is_empty() { "terms accepted by the user".to_owned() } else { format!("unclear terms accepted by the user: {text}") };
    if !crate::models::accept_terms(s, &rec, sc.clone(), &note)? {
        return Err(bad(C, "the record has no file: it cannot be accepted"));
    }
    Ok(json!({"model": rec.id.as_str(), "accepted": true, "scope": scope_json(&sc)}))
}

/// Takes an acceptance back (`human_only`), in the preferences and in the database copy.
fn revoke(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.license.revoke";
    let rec = record(p, C)?;
    let sc = scope(p);
    let mut prefs = s.prefs.clone();
    let revoked = prefs.model_acceptances.revoke(&rec, sc.clone());
    if revoked {
        s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
        if let (Some(j), Some(h)) = (&s.model_journal, weight_hash(&rec)) {
            j.revoked(rec.id.as_str(), h.as_str(), &sc);
        }
    }
    Ok(json!({"model": rec.id.as_str(), "revoked": revoked, "scope": scope_json(&sc)}))
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        q("models.license.pending", "Pending Model Licences", "{}", pending),
        q("models.license.status", "Model Licence Status", r#"{"record":ModelRecord,"project":string?}"#, status),
        q("models.license.accept", "Accept Model Terms (human only)", r#"{"record":ModelRecord,"project":string?}"#, accept),
        q("models.license.revoke", "Revoke Model Terms (human only)", r#"{"record":ModelRecord,"project":string?}"#, revoke),
    ]
}
