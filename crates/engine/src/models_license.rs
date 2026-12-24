//! The licence commands of the model manager (CFA4-NVIDIA-BUILD-MODEL-MANAGER-001 plan 1.7, 6h, E5a).
//!
//! Accepting unclear terms is a human decision (R5.12): `models.license.accept` and
//! `models.license.revoke` are `human_only`, so only the GUI's own user-gesture path
//! (`Session::execute_human`) runs them; the CLI, the MCP and the control channel refuse them.
//! `models.license.status` only reads. A licence still warns and asks, it never blocks (D2), and
//! nothing here downloads or runs a model.

use cfa4_ai_models::{ModelRecord, Scope, acceptance::weight_hash};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::{EngineError, Result, Session};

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
    if warnings.is_empty() {
        return Err(bad(C, "the licence has no warning: there is nothing to accept"));
    }
    let text = warnings.iter().map(|w| format!("{w:?}")).collect::<Vec<_>>().join(", ");
    let sc = scope(p);
    if !crate::models::accept_terms(s, &rec, sc.clone(), &format!("unclear terms accepted by the user: {text}"))? {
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
        q("models.license.status", "Model Licence Status", r#"{"record":ModelRecord,"project":string?}"#, status),
        q("models.license.accept", "Accept Model Terms (human only)", r#"{"record":ModelRecord,"project":string?}"#, accept),
        q("models.license.revoke", "Revoke Model Terms (human only)", r#"{"record":ModelRecord,"project":string?}"#, revoke),
    ]
}
