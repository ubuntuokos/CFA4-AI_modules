//! Agent skills as engine commands (SKILLEVALUATOR P1; P-terv 4. pont, P-Q1/P-Q3).
//!
//! Eighteen `skill.*` commands (the two `skill.harness.*` ones are P4b). `skill.list`, `skill.report` and `skill.state` read the file registry directly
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
const MAX_TEXT: usize = 2000;
const MAX_INSTALL_ROWS: usize = 200;
const VERDICTS: [&str; 3] = ["APPROVE", "CAUTION", "REJECT"];
const MAX_ACKNOWLEDGED: usize = 200;
const MAX_SOURCES: usize = 20;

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

/// Who the audit names. The engine decides it from the path the command came in on, never the caller: only the
/// GUI's user-gesture path is a person; MCP, CLI, control channel and AI jobs are agents.
fn actor(s: &Session) -> &'static str {
    if s.human_gesture { "os_user" } else { "agent" }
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

/// A draft outside the registry: a new skill, a copy of one or a merge of several (plan 18.3), or an earlier
/// draft opened again. The entry point chooses the folder; no caller gives a path.
fn draft(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.draft";
    let mut args = vec!["draft".to_string()];
    match (p.get("draft"), p.get("from")) {
        (Some(_), Some(_)) => return Err(bad(CMD, "draft or from, not both")),
        (Some(_), None) => {
            let ident = text(CMD, p, "draft", true)?.unwrap_or_default();
            args.push(format!("--draft={ident}"));
        }
        (None, Some(Value::Array(items))) if items.len() <= MAX_SOURCES => {
            for item in items {
                let id = skill_id(CMD, &json!({ "id": item }))?;
                args.extend(a(&["--from", &id]));
            }
        }
        (None, None | Some(Value::Null)) => {}
        _ => return Err(bad(CMD, format!("from: a list of at most {MAX_SOURCES} skill ids"))),
    }
    call(args)
}

/// Read only: the drafts that were not saved yet.
fn drafts(_: &mut Session, _: &Value) -> Result<Value> {
    call(a(&["drafts"]))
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

fn gate(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.gate";
    let id = skill_id(CMD, p)?;
    call(vec!["gate".into(), id, "--actor".into(), actor(s).into()])
}

fn activate(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.activate";
    confirmed(CMD, p)?;
    let id = skill_id(CMD, p)?;
    let mut args = vec!["activate".into(), id, "--actor".into(), actor(s).into(), "--confirm".into()];
    if let Some(r) = text(CMD, p, "override_reason", false)? {
        args.extend(a(&["--override-reason", r]));
    }
    call(args)
}

fn deactivate(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.deactivate";
    let id = skill_id(CMD, p)?;
    call(vec!["deactivate".into(), id, "--actor".into(), actor(s).into()])
}

fn quarantine(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.quarantine";
    let id = skill_id(CMD, p)?;
    let reason = text(CMD, p, "reason", true)?.unwrap_or_default();
    call(vec!["quarantine".into(), id, "--actor".into(), actor(s).into(), "--reason".into(), reason.into()])
}

fn release(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.release";
    confirmed(CMD, p)?;
    let id = skill_id(CMD, p)?;
    call(vec!["release".into(), id, "--actor".into(), actor(s).into(), "--confirm".into()])
}

/// A person's review of the skill (D-Q4, D61). `human_only`; `acknowledge` lists the reasons the person accepts.
fn review(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.review";
    confirmed(CMD, p)?;
    let verdict = text(CMD, p, "verdict", true)?.unwrap_or_default();
    if !VERDICTS.contains(&verdict) {
        return Err(bad(CMD, format!("verdict: one of {}", VERDICTS.join(", "))));
    }
    let note = text(CMD, p, "note", true)?.unwrap_or_default();
    let acknowledged = match p.get("acknowledge") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) if a.len() <= MAX_ACKNOWLEDGED => a
            .iter()
            .map(|v| v.as_str().filter(|x| !x.is_empty() && x.len() <= MAX_TEXT && !x.contains('\0')).ok_or_else(|| bad(CMD, "acknowledge: a list of texts")))
            .collect::<Result<Vec<_>>>()?,
        _ => return Err(bad(CMD, "acknowledge: a list of texts")),
    };
    let id = skill_id(CMD, p)?;
    let mut args = vec!["review".into(), id, "--actor".into(), actor(s).into(), format!("--verdict={verdict}"), format!("--note={note}")];
    args.extend(acknowledged.iter().map(|x| format!("--acknowledge={x}")));
    call(args)
}

/// Read only: the skill's files as bounded text and a fresh, not stored report, for the review window.
fn files(_: &mut Session, p: &Value) -> Result<Value> {
    let id = skill_id("skill.files", p)?;
    call(vec!["files".into(), id])
}

/// Erases a skill's registry entry (content, reports, state log); only a content-free tombstone stays. Plan 15.5, PK-5.
fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.delete";
    confirmed(CMD, p)?;
    let id = skill_id(CMD, p)?;
    let mut args = vec!["delete".into(), id, "--actor".into(), actor(s).into(), "--confirm".into()];
    if let Some(r) = text(CMD, p, "reason", false)? {
        args.extend(a(&["--reason", r]));
    }
    call(args)
}

const HARNESS_SCOPES: [&str; 2] = ["user", "project"];

/// Arguments shared by `skill.harness.install` and `…uninstall`. Dry run is the default: the entry point writes
/// only when `dry_run` is `false` *and* `confirm` is `true`. `skill.harness.install` is `human_only` (R5.12).
fn harness_args(s: &Session, cmd: &str, verb: &str, p: &Value) -> Result<Vec<String>> {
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
    let mut args = vec![verb.into(), id, "--actor".into(), actor(s).into(), "--scope".into(), scope.into()];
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

fn harness_install(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "skill.harness.install";
    let mut args = harness_args(s, CMD, "harness-install", p)?;
    if p.get("overwrite").and_then(Value::as_bool) == Some(true) {
        args.push("--overwrite".into());
    }
    call(args)
}

fn harness_uninstall(s: &mut Session, p: &Value) -> Result<Value> {
    call(harness_args(s, "skill.harness.uninstall", "harness-uninstall", p)?)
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
    // the installed copies are looked at now, not taken from the stored report: they change on disk
    let installs = if dir.join("installs.jsonl").is_file() { Some(installs_of(&id)) } else { None };
    let mut out = report_body(&id, &dir, format)?;
    match installs {
        Some(Ok(rows)) => out["installs"] = rows,
        Some(Err(e)) => out["installs_error"] = Value::String(e.to_string()),
        None => {}
    }
    Ok(out)
}

/// `[{target, status}]` of the entry's installed copies, `status`: intact, changed, missing or replaced.
fn installs_of(id: &str) -> Result<Value> {
    let data = call(a(&["installs", id]))?;
    let rows = data.get("installs").and_then(Value::as_array).ok_or_else(|| EngineError::Other("SKILLQA_OUTPUT_INVALID: no installs in the answer".into()))?;
    let field = |row: &Value, key: &str| Value::String(cfa4_skills::envelope::clean_text(row.get(key).and_then(Value::as_str).unwrap_or_default(), MAX_TEXT));
    Ok(Value::Array(rows.iter().take(MAX_INSTALL_ROWS).map(|r| json!({"target": field(r, "target"), "status": field(r, "status")})).collect()))
}

fn report_body(id: &str, dir: &std::path::Path, format: &str) -> Result<Value> {
    if format == "json"
        && let Some(stored) = registry::latest_report(dir)
    {
        return Ok(json!({"input_sha256": id, "report": stored.map_err(|e| fail(&e))?, "stored": true}));
    }
    let data = call(vec!["report".into(), id.into(), "--format".into(), format.into()])?;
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

/// The router's read-only view of one skill (`cfa4.skillqa.state/1`, ORCHESTRATION SK-O5). It takes the full
/// `input_sha256` only, so a consumer pins the content; it writes nothing.
fn state(_: &mut Session, p: &Value) -> Result<Value> {
    let id = text("skill.state", p, "id", true)?.unwrap_or_default();
    cfa4_skills::state::skill_state(&root()?, id).map(|v| v.to_json()).map_err(|e| fail(&e))
}

fn query(id: &'static str, label: &'static str, params: &'static str, run: crate::commands::Run) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false }
}

// The menu path is data (DG-09): no fixed "AI Tools" menu, so none is set here. None of these
// touch the project, so none is journaled; the audit trail is the entry point's `cfa4_audit` event.
pub(crate) fn commands() -> Vec<CommandSpec> {
    vec![
        query("skill.import", "Import Skill…", r#"{"path":str,"origin":str?}"#, import),
        query("skill.draft", "Draft Skill", r#"{"from":[str]?,"draft":str?}"#, draft),
        query("skill.drafts", "List Skill Drafts", "{}", drafts),
        query("skill.validate", "Validate Skill", r#"{"id":str,"mode":"quick|full|security|compat|revalidate"?}"#, validate),
        query("skill.scan", "Scan Skill for Security Issues", r#"{"id":str}"#, scan),
        query("skill.gate", "Evaluate Skill Gate", r#"{"id":str}"#, gate),
        query("skill.activate", "Activate Skill", r#"{"id":str,"confirm":true,"override_reason":str?}"#, activate),
        query("skill.deactivate", "Deactivate Skill", r#"{"id":str}"#, deactivate),
        query("skill.quarantine", "Quarantine Skill", r#"{"id":str,"reason":str}"#, quarantine),
        query("skill.release", "Release Skill from Quarantine", r#"{"id":str,"confirm":true}"#, release),
        query("skill.review", "Review Skill", r#"{"id":str,"verdict":"APPROVE|CAUTION|REJECT","note":str,"confirm":true,"acknowledge":[str]?}"#, review),
        query("skill.files", "Show Skill Files", r#"{"id":str}"#, files),
        query("skill.delete", "Delete Skill", r#"{"id":str,"confirm":true,"reason":str?}"#, delete),
        query(
            "skill.harness.install",
            "Install Skill into Harness",
            r#"{"id":str,"harness":"claude-code"?,"scope":"user|project"?,"project_dir":str?,"dry_run":bool?,"confirm":bool?,"overwrite":bool?}"#,
            harness_install,
        ),
        query(
            "skill.harness.uninstall",
            "Uninstall Skill from Harness",
            r#"{"id":str,"harness":"claude-code"?,"scope":"user|project"?,"project_dir":str?,"dry_run":bool?,"confirm":bool?}"#,
            harness_uninstall,
        ),
        query("skill.report", "Skill Report", r#"{"id":str,"format":"json|md"?}"#, report),
        query("skill.state", "Skill State", r#"{"id":str}"#, state),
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
    fn eighteen_commands_with_unique_ids() {
        let c = commands();
        assert_eq!(c.len(), 18);
        let mut ids: Vec<_> = c.iter().map(|s| s.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 18);
        assert!(c.iter().all(|s| s.id.starts_with("skill.") && !s.journal && s.menu.is_empty()));
    }

    #[test]
    fn registered_in_the_engine() {
        for id in ["skill.import", "skill.activate", "skill.release", "skill.delete", "skill.list"] {
            assert!(crate::commands::find(id).is_some(), "{id}");
        }
    }

    #[test]
    fn state_takes_a_full_id_and_is_open_to_agents() {
        let mut s = Session::default();
        for bad_id in ["deadbeef", "../x"] {
            let e = s.execute("skill.state", json!({"id": bad_id})).unwrap_err();
            assert!(code_of(&e).contains("SKILL_INVALID_ID"), "{e}");
        }
        assert!(s.execute("skill.state", json!({})).is_err());
        // an unknown skill is a view that fails closed, not an error (the registry root comes from the environment)
        if let Ok(v) = s.execute("skill.state", json!({"id": "0".repeat(64)})) {
            assert_eq!(v["state"], "QUARANTINED");
            assert_eq!(v["problem"], "SKILL_NOT_FOUND");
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
        for wrong in [json!({"from": "x"}), json!({"from": ["../x"]}), json!({"draft": 3}), json!({"draft": "a", "from": []})] {
            assert!(draft(&mut s, &wrong).is_err(), "{wrong}");
        }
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
        assert!(harness_args(&s, "c", "harness-install", &json!({"id": 3})).is_err());
        assert!(harness_install(&mut s, &json!({"id": "deadbeef", "scope": "world"})).is_err());
        assert!(harness_install(&mut s, &json!({"id": "deadbeef", "dry_run": "no"})).is_err());
    }

    /// The five commands that widen or erase what an agent may load (editor ADR 0026, amendment 1).
    const HUMAN: [&str; 5] = ["skill.activate", "skill.review", "skill.release", "skill.delete", "skill.harness.install"];

    #[test]
    fn exposing_and_erasing_commands_are_human_only() {
        let mut s = Session::default();
        for id in HUMAN {
            // refused before any parameter, registry or process is looked at
            let e = s.execute(id, json!({"id": "deadbeef", "confirm": true, "actor": "os_user"})).unwrap_err();
            // by message, not by variant: the editor's copy of this file has its own error name for the refusal
            let text = e.to_string();
            assert!(text.contains("human_only") || text.starts_with("HUMAN_ONLY_REFUSED"), "{id}: {e}");
            assert!(text.contains(&format!("`{id}`")), "{id}: {e}");
            // the GUI's own path gets past the gate, to the parameter checks
            let e = s.execute_human(id, json!({})).unwrap_err();
            assert!(matches!(e, EngineError::BadParams { .. }), "{id}: {e}");
            assert!(crate::ai_tools::is_human_only(id), "{id}");
        }
        // narrowing stays open to agents
        for id in ["skill.deactivate", "skill.quarantine", "skill.harness.uninstall", "skill.gate"] {
            assert!(!crate::ai_tools::is_human_only(id), "{id}");
        }
    }

    #[test]
    fn the_actor_comes_from_the_path_not_from_the_caller() {
        let mut s = Session::default();
        assert_eq!(actor(&s), "agent");
        s.human_gesture = true;
        assert_eq!(actor(&s), "os_user");
        assert!(commands().iter().all(|c| !c.params.contains("actor")));
    }

    #[test]
    fn review_checks_its_parameters_first() {
        let mut s = Session::default();
        let base = json!({"id": "../x", "verdict": "APPROVE", "note": "n", "confirm": true});
        assert!(code_of(&review(&mut s, &base).unwrap_err()).contains("SKILL_INVALID_ID"));
        for (key, value) in [("confirm", json!(false)), ("verdict", json!("OK")), ("note", json!("")), ("acknowledge", json!([1])), ("acknowledge", json!("x"))]
        {
            let mut p = base.clone();
            p[key] = value;
            let e = code_of(&review(&mut s, &p).unwrap_err());
            assert!(e.contains(key), "{key}: {e}");
        }
    }

    #[test]
    fn text_limits() {
        let long = "a".repeat(MAX_TEXT + 1);
        assert!(text("c", &json!({"k": long}), "k", false).is_err());
        assert!(text("c", &json!({"k": ""}), "k", false).is_err());
        assert_eq!(text("c", &json!({}), "k", false).unwrap(), None);
    }
}
