//! The run approval commands of the model manager (CFA4-NVIDIA-BUILD-MODEL-MANAGER-001 plan 1.8, D4, F3).
//!
//! Allowing a model to run for a module is a human decision (R5.12): `models.run.approve` and
//! `models.run.revoke` are `human_only`, so only the GUI's own user-gesture path
//! (`Session::execute_human`) runs them; the CLI, the MCP and the control channel refuse them.
//! `models.run.status` only reads. The record is its own (not the licence acceptance, not a model
//! state), tied to the model, its weights hash and the module. A licence that still needs the user's
//! acceptance must be accepted first (`models.license.accept`). Nothing here starts or loads a model.

use cfa4_ai_models::{ModelRecord, acceptance::weight_hash, run_approval::check_module};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::{EngineError, Result, Session};

fn record(p: &Value, cmd: &str) -> Result<ModelRecord> {
    let rec: ModelRecord =
        serde_json::from_value(p.get("record").cloned().ok_or_else(|| bad(cmd, "`record` is required"))?).map_err(|e| bad(cmd, e.to_string()))?;
    rec.validate().map_err(|e| bad(cmd, e.to_string()))?;
    Ok(rec)
}

fn module<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    let m = str_p(p, "module").ok_or_else(|| bad(cmd, "`module` is required"))?;
    check_module(m).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(m)
}

/// The approvals of this model and weights hash; with `module`, whether that one is approved.
fn status(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.run.status";
    let rec = record(p, C)?;
    let approvals: Vec<Value> = s.prefs.model_run_approvals.for_model(&rec).map(|a| json!({"module": a.module, "approvedAt": a.approved_at})).collect();
    let approved = match str_p(p, "module") {
        Some(m) => {
            check_module(m).map_err(|e| bad(C, e.to_string()))?;
            Some(s.prefs.model_run_approvals.is_approved(&rec, m))
        }
        None => None,
    };
    Ok(json!({
        "model": rec.id.as_str(),
        "weightSha256": weight_hash(&rec).map(|h| h.as_str().to_owned()),
        "needsLicenseAcceptance": s.prefs.model_acceptances.needs_acceptance(&rec, None),
        "approved": approved,
        "approvals": approvals,
    }))
}

/// Records the user's approval to run the model for a module (`human_only`).
fn approve(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.run.approve";
    let rec = record(p, C)?;
    let m = module(p, C)?;
    if s.prefs.model_acceptances.needs_acceptance(&rec, None) {
        return Err(bad(C, "the licence terms are not accepted yet: accept them with `models.license.accept` first"));
    }
    let mut prefs = s.prefs.clone();
    let added = prefs.model_run_approvals.approve(&rec, m, crate::models::unix_now()).map_err(|e| bad(C, e.to_string()))?;
    if weight_hash(&rec).is_none() {
        return Err(bad(C, "the record has no file: it cannot be approved"));
    }
    if added {
        s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    }
    if let Some(j) = &s.model_journal {
        j.used(&rec, m);
    }
    Ok(json!({"model": rec.id.as_str(), "module": m, "approved": true, "new": added}))
}

/// Takes an approval back (`human_only`).
fn revoke(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.run.revoke";
    let rec = record(p, C)?;
    let m = module(p, C)?;
    let mut prefs = s.prefs.clone();
    let revoked = prefs.model_run_approvals.revoke(&rec, m);
    if revoked {
        s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    }
    Ok(json!({"model": rec.id.as_str(), "module": m, "revoked": revoked}))
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        q("models.run.status", "Model Run Approval Status", r#"{"record":ModelRecord,"module":string?}"#, status),
        q("models.run.approve", "Approve Model Run (human only)", r#"{"record":ModelRecord,"module":string}"#, approve),
        q("models.run.revoke", "Revoke Model Run Approval (human only)", r#"{"record":ModelRecord,"module":string}"#, revoke),
    ]
}
