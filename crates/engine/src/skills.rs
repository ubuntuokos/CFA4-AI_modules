//! Agent skills as engine commands (SKILLEVALUATOR P1; P-terv 4. pont, P-Q1/P-Q3).
//!
//! Thirteen `skill.*` commands (the two `skill.harness.*` ones are P4b). `skill.list` and `skill.report` read the file registry directly
//! (`cfa4-skills`), so they work without Python; the rest call the `cfa4_devtools.skillqa` entry
//! point through the bounded runner. The policy and the gate logic live in the Python entry point
//! only; the audit event of every changing verb is written there and fails closed
//! (`AUDIT_UNAVAILABLE`). A skill is hostile data: it is never executed by any of these commands.
//!
//! Errors carry the stable English code first (`GATE_BLOCKED: …`), which the GUI translates.

use std::path::PathBuf;

use cfa4_skills::registry;
use cfa4_skills::runner::{self, RunnerSpec};
use cfa4_skills::{Envelope, SkillsError};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad};
use crate::{EngineError, Result, Session};

const MODES: [&str; 5] = ["quick", "full", "security", "compat", "revalidate"];
const ACTORS: [&str; 3] = ["os_user", "agent", "system"];
const MAX_TEXT: usize = 2000;

fn fail(e: &SkillsError) -> EngineError {
    EngineError::Other(e.to_string())
}

fn root() -> Result<PathBuf> {
    registry::default_root().ok_or_else(|| EngineError::Other("SKILL_IO_ERROR: no registry location (set CFA4_SKILLS_HOME or HOME)".into()))
}

fn text<'a>(cmd: &str, p: &'a Value, key: &str, required: bool) -> Result<Option<&'a str>> {
    match p.get(key) {
        None | Some(Value::Null) if !required => Ok(None),
        Some(Value::String(s)) if !s.is_empty() && s.len() <= MAX_TEXT && !s.contains('\0') => Ok(Some(s)),
        _ => Err(bad(cmd, format!("{key}: a non-empty text of at most {MAX_TEXT} bytes{}", if required { "" } else { " (optional)" }))),
    }
}

/// The full id of the skill named by `id` (a full id or a unique prefix).
fn skill_id(cmd: &str, p: &Value) -> Result<String> {
    let ident = text(cmd, p, "id", true)?.unwrap_or_default();
    let dir = registry::resolve_id(&root()?, ident).map_err(|e| fail(&e))?;
    dir.file_name().and_then(|n| n.to_str()).map(str::to_string).ok_or_else(|| EngineError::Other("SKILL_NOT_FOUND: bad registry entry".into()))
}

fn actor(cmd: &str, p: &Value) -> Result<String> {
    let a = text(cmd, p, "actor", false)?.unwrap_or("agent");
    if ACTORS.contains(&a) { Ok(a.to_string()) } else { Err(bad(cmd, format!("actor: one of {}", ACTORS.join(", ")))) }
}

fn confirmed(cmd: &str, p: &Value) -> Result<()> {
    if p.get("confirm").and_then(Value::as_bool) == Some(true) { Ok(()) } else { Err(bad(cmd, "confirm: true is required (nothing changes without it)")) }
}

fn call(args: Vec<String>) -> Result<Value> {
    let spec = RunnerSpec::from_env().map_err(|e| fail(&e))?;
    let envelope: Envelope = runner::run(&spec, &args).map_err(|e| fail(&e))?;
    envelope.into_result().map_err(|e| fail(&e))
}

fn a(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_string()).collect()
}

fn import(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.import";
    let path = text(CMD, p, "path", true)?.unwrap_or_default();
    let mut args = a(&["import", path]);
    if let Some(o) = text(CMD, p, "origin", false)? {
        args.extend(a(&["--origin", o]));
    }
    call(args)
}

fn validate(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.validate";
    let id = skill_id(CMD, p)?;
    let mode = text(CMD, p, "mode", false)?.unwrap_or("full");
    if !MODES.contains(&mode) {
        return Err(bad(CMD, format!("mode: one of {}", MODES.join(", "))));
    }
    call(vec!["validate".into(), id, "--mode".into(), mode.into()])
}

fn scan(_: &mut Session, p: &Value) -> Result<Value> {
    let id = skill_id("skill.scan", p)?;
    call(vec!["scan".into(), id, "--record".into()])
}

fn gate(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.gate";
    let id = skill_id(CMD, p)?;
    call(vec!["gate".into(), id, "--actor".into(), actor(CMD, p)?])
}

fn activate(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.activate";
    confirmed(CMD, p)?;
    let id = skill_id(CMD, p)?;
    let mut args = vec!["activate".into(), id, "--actor".into(), actor(CMD, p)?, "--confirm".into()];
    if let Some(r) = text(CMD, p, "override_reason", false)? {
        args.extend(a(&["--override-reason", r]));
    }
    call(args)
}

fn deactivate(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.deactivate";
    let id = skill_id(CMD, p)?;
    call(vec!["deactivate".into(), id, "--actor".into(), actor(CMD, p)?])
}

fn quarantine(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.quarantine";
    let id = skill_id(CMD, p)?;
    let reason = text(CMD, p, "reason", true)?.unwrap_or_default();
    call(vec!["quarantine".into(), id, "--actor".into(), actor(CMD, p)?, "--reason".into(), reason.into()])
}

fn release(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.release";
    confirmed(CMD, p)?;
    let id = skill_id(CMD, p)?;
    call(vec!["release".into(), id, "--actor".into(), actor(CMD, p)?, "--confirm".into()])
}

/// Erases a skill's registry entry (content, reports, state log); only a content-free tombstone stays. Plan 15.5, PK-5.
fn delete(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.delete";
    confirmed(CMD, p)?;
    let id = skill_id(CMD, p)?;
    let mut args = vec!["delete".into(), id, "--actor".into(), actor(CMD, p)?, "--confirm".into()];
    if let Some(r) = text(CMD, p, "reason", false)? {
        args.extend(a(&["--reason", r]));
    }
    call(args)
}

const HARNESS_SCOPES: [&str; 2] = ["user", "project"];

/// Arguments shared by `skill.harness.install` and `…uninstall`. Dry run is the default: the entry point writes
/// only when `dry_run` is `false` *and* `confirm` is `true`; `human_only` (R5.12, ADR 0017) is attached when the
/// editor-side mechanism exists (plan 23.2), until then `confirm` is the guard.
fn harness_args(cmd: &str, verb: &str, p: &Value) -> Result<Vec<String>> {
    let flag = |key: &str| -> Result<Option<bool>> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            _ => Err(bad(cmd, format!("{key}: true or false"))),
        }
    };
    let real = flag("dry_run")? == Some(false);
    if real {
        confirmed(cmd, p)?;
    }
    let scope = text(cmd, p, "scope", false)?.unwrap_or("user");
    if !HARNESS_SCOPES.contains(&scope) {
        return Err(bad(cmd, format!("scope: one of {}", HARNESS_SCOPES.join(", "))));
    }
    let id = skill_id(cmd, p)?;
    let mut args = vec![verb.into(), id, "--actor".into(), actor(cmd, p)?, "--scope".into(), scope.into()];
    if let Some(h) = text(cmd, p, "harness", false)? {
        args.extend(a(&["--harness", h]));
    }
    if let Some(d) = text(cmd, p, "project_dir", false)? {
        args.extend(a(&["--project-dir", d]));
    }
    if real {
        args.push("--no-dry-run".into());
    }
    if flag("confirm")? == Some(true) {
        args.push("--confirm".into());
    }
    Ok(args)
}

fn harness_install(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.harness.install";
    let mut args = harness_args(CMD, "harness-install", p)?;
    if p.get("overwrite").and_then(Value::as_bool) == Some(true) {
        args.push("--overwrite".into());
    }
    call(args)
}

fn harness_uninstall(_: &mut Session, p: &Value) -> Result<Value> {
    call(harness_args("skill.harness.uninstall", "harness-uninstall", p)?)
}

/// The newest stored report, read from the registry; built by the entry point only when none exists yet.
fn report(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.report";
    let id = skill_id(CMD, p)?;
    let format = text(CMD, p, "format", false)?.unwrap_or("json");
    if !["json", "md"].contains(&format) {
        return Err(bad(CMD, "format: json or md"));
    }
    let dir = root()?.join(&id);
    if format == "json"
        && let Some(stored) = registry::latest_report(&dir)
    {
        return Ok(json!({"input_sha256": id, "report": stored.map_err(|e| fail(&e))?, "stored": true}));
    }
    let data = call(vec!["report".into(), id, "--format".into(), format.into()])?;
    let report = data.get("report").ok_or_else(|| EngineError::Other("SKILLQA_OUTPUT_INVALID: no report in the answer".into()))?;
    let checked = registry::check_report(report).map_err(|e| fail(&e))?;
    let mut out = json!({"report": checked, "stored": false});
    if let Some(md) = data.get("markdown").and_then(Value::as_str) {
        out["markdown"] = Value::String(cfa4_skills::envelope::clean_text(md, 200_000));
    }
    Ok(out)
}

fn list(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.list";
    let state = text(CMD, p, "state", false)?;
    let needle = text(CMD, p, "text", false)?.map(str::to_lowercase);
    let gate = text(CMD, p, "gate", false)?;
    let dir = root()?;
    let mut rows = registry::list(&dir);
    rows.retain(|r| {
        state.is_none_or(|s| r["state"] == s) && needle.as_deref().is_none_or(|n| r["name"].as_str().is_some_and(|x| x.to_lowercase().contains(n)))
    });
    if let Some(g) = gate {
        // Only the stored report knows the gate; skills without one never match.
        rows.retain(|r| {
            let id = r["input_sha256"].as_str().unwrap_or_default();
            registry::latest_report(&dir.join(id)).and_then(std::result::Result::ok).is_some_and(|rep| rep["gate"] == g)
        });
    }
    Ok(json!({"skills": rows, "count": rows.len()}))
}

fn query(id: &'static str, label: &'static str, params: &'static str, run: crate::commands::Run) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false }
}

// The menu path is data (DG-09): no fixed "AI Tools" menu, so none is set here. None of these
// touch the project, so none is journaled; the audit trail is the entry point's `cfa4_audit` event.
pub(crate) fn commands() -> Vec<CommandSpec> {
    vec![
        query("skill.import", "Import Skill…", r#"{"path":str,"origin":str?}"#, import),
        query("skill.validate", "Validate Skill", r#"{"id":str,"mode":"quick|full|security|compat|revalidate"?}"#, validate),
        query("skill.scan", "Scan Skill for Security Issues", r#"{"id":str}"#, scan),
        query("skill.gate", "Evaluate Skill Gate", r#"{"id":str,"actor":"os_user|agent|system"?}"#, gate),
        query("skill.activate", "Activate Skill", r#"{"id":str,"confirm":true,"override_reason":str?,"actor":str?}"#, activate),
        query("skill.deactivate", "Deactivate Skill", r#"{"id":str,"actor":str?}"#, deactivate),
        query("skill.quarantine", "Quarantine Skill", r#"{"id":str,"reason":str,"actor":str?}"#, quarantine),
        query("skill.release", "Release Skill from Quarantine", r#"{"id":str,"confirm":true,"actor":str?}"#, release),
        query("skill.delete", "Delete Skill", r#"{"id":str,"confirm":true,"reason":str?,"actor":str?}"#, delete),
        query(
            "skill.harness.install",
            "Install Skill into Harness",
            r#"{"id":str,"harness":"claude-code"?,"scope":"user|project"?,"project_dir":str?,"dry_run":bool?,"confirm":bool?,"overwrite":bool?,"actor":str?}"#,
            harness_install,
        ),
        query(
            "skill.harness.uninstall",
            "Uninstall Skill from Harness",
            r#"{"id":str,"harness":"claude-code"?,"scope":"user|project"?,"project_dir":str?,"dry_run":bool?,"confirm":bool?,"actor":str?}"#,
            harness_uninstall,
        ),
        query("skill.report", "Skill Report", r#"{"id":str,"format":"json|md"?}"#, report),
        query("skill.list", "List Skills", r#"{"state":str?,"gate":"PASS|WARN|REVIEW|BLOCK"?,"text":str?}"#, list),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code_of(e: &EngineError) -> String {
        e.to_string()
    }

    #[test]
    fn thirteen_commands_with_unique_ids() {
        let c = commands();
        assert_eq!(c.len(), 13);
        let mut ids: Vec<_> = c.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 13);
        assert!(c.iter().all(|s| s.id.starts_with("skill.") && !s.journal && s.menu.is_empty()));
    }

    #[test]
    fn registered_in_the_engine() {
        for id in ["skill.import", "skill.activate", "skill.release", "skill.delete", "skill.list"] {
            assert!(crate::commands::find(id).is_some(), "{id}");
        }
    }

    #[test]
    fn parameters_are_checked_before_anything_runs() {
        let mut s = Session::default();
        assert!(code_of(&import(&mut s, &json!({})).unwrap_err()).contains("path"));
        assert!(import(&mut s, &json!({"path": 3})).is_err());
        assert!(import(&mut s, &json!({"path": "a\0b"})).is_err());
        assert!(code_of(&activate(&mut s, &json!({"id": "deadbeef"})).unwrap_err()).contains("confirm"));
        assert!(code_of(&activate(&mut s, &json!({"id": "deadbeef", "confirm": "yes"})).unwrap_err()).contains("confirm"));
        assert!(code_of(&release(&mut s, &json!({"id": "deadbeef"})).unwrap_err()).contains("confirm"));
        assert!(code_of(&delete(&mut s, &json!({"id": "deadbeef"})).unwrap_err()).contains("confirm"));
        assert!(code_of(&delete(&mut s, &json!({"id": "../x", "confirm": true})).unwrap_err()).contains("SKILL_INVALID_ID"));
        assert!(code_of(&quarantine(&mut s, &json!({"id": "../x", "reason": "r"})).unwrap_err()).contains("SKILL_INVALID_ID"));
        assert!(report(&mut s, &json!({"id": "x"})).is_err());
        assert!(validate(&mut s, &json!({"id": "deadbeef", "mode": "weird"})).is_err());
    }

    #[test]
    fn harness_commands_check_their_parameters_first() {
        let mut s = Session::default();
        assert!(crate::commands::find("skill.harness.install").is_some());
        assert!(crate::commands::find("skill.harness.uninstall").is_some());
        // a real run (dry_run:false) is refused without confirm, before any registry or process is touched
        for run in [harness_install, harness_uninstall] {
            let e = run(&mut s, &json!({"id": "deadbeef", "dry_run": false}));
            assert!(code_of(&e.unwrap_err()).contains("confirm"));
        }
        assert!(code_of(&harness_install(&mut s, &json!({"id": "../x"})).unwrap_err()).contains("SKILL_INVALID_ID"));
        assert!(harness_args("c", "harness-install", &json!({"id": 3})).is_err());
        assert!(harness_install(&mut s, &json!({"id": "deadbeef", "scope": "world"})).is_err());
        assert!(harness_install(&mut s, &json!({"id": "deadbeef", "dry_run": "no"})).is_err());
    }

    #[test]
    fn actor_and_text_limits() {
        assert!(actor("c", &json!({"actor": "root"})).is_err());
        assert_eq!(actor("c", &json!({})).unwrap(), "agent");
        assert_eq!(actor("c", &json!({"actor": "os_user"})).unwrap(), "os_user");
        let long = "a".repeat(MAX_TEXT + 1);
        assert!(text("c", &json!({"k": long}), "k", false).is_err());
        assert!(text("c", &json!({"k": ""}), "k", false).is_err());
        assert_eq!(text("c", &json!({}), "k", false).unwrap(), None);
    }
}
