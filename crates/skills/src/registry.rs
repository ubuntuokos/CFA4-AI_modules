//! A read-only view of the file registry written by `cfa4_devtools.skillqa`.
//!
//! Layout (D1/D5): `<root>/<input_sha256>/{manifest.json, state.jsonl, reports/<report_id>.json}`.
//! This module never writes; every write goes through the Python entry point. All files are
//! hostile data: sizes are bounded, JSON is checked against the report schema's required fields,
//! and every string is stripped of control characters.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::envelope::{SkillsError, clean_text};

pub const REPORT_SCHEMA: &str = "cfa4.skillqa.report/1";
/// Largest file read from the registry.
pub const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_STRING: usize = 4000;
const MAX_DEPTH: usize = 12;
const MAX_ROWS: usize = 10_000;

/// The required top-level fields of a report (the JSON Schema `required` list).
const REPORT_REQUIRED: [&str; 17] = [
    "schema",
    "report_id",
    "input_sha256",
    "origin",
    "created_at",
    "policy_version",
    "rules_version",
    "scanner",
    "coverage",
    "incomplete",
    "mandatory_checks",
    "review",
    "findings",
    "harness",
    "gate",
    "state",
    "notes",
];

/// The registry root: `CFA4_SKILLS_HOME`, else `$XDG_DATA_HOME/cfa4/skills`, else `~/.local/share/cfa4/skills`.
pub fn default_root() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(p) = var("CFA4_SKILLS_HOME") {
        return Some(p);
    }
    let data = var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))?;
    Some(data.join("cfa4/skills"))
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_report_id(s: &str) -> bool {
    // r20261212T210000Z-abcdef
    let b = s.as_bytes();
    b.len() == 24
        && b[0] == b'r'
        && b[1..9].iter().all(u8::is_ascii_digit)
        && b[9] == b'T'
        && b[10..16].iter().all(u8::is_ascii_digit)
        && b[16] == b'Z'
        && b[17] == b'-'
        && b[18..].iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// Resolves a full id or a unique prefix (at least 8 hex characters) to the skill directory.
pub fn resolve_id(root: &Path, ident: &str) -> Result<PathBuf, SkillsError> {
    if ident.len() < 8 || ident.len() > 64 || !ident.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(SkillsError::BadId("a skill id is at least 8 lower-case hex characters".into()));
    }
    if is_sha256(ident) {
        let dir = root.join(ident);
        return if dir.join("manifest.json").is_file() { Ok(dir) } else { Err(SkillsError::NotFound(ident.into())) };
    }
    let mut found = None;
    for name in dir_names(root) {
        if is_sha256(&name) && name.starts_with(ident) {
            if found.is_some() {
                return Err(SkillsError::BadId(format!("{ident} matches more than one skill")));
            }
            found = Some(root.join(name));
        }
    }
    found.ok_or_else(|| SkillsError::NotFound(ident.into()))
}

fn dir_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(std::result::Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

fn read_json(path: &Path) -> Option<Value> {
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > MAX_FILE {
        return None;
    }
    serde_json::from_slice(&buf).ok()
}

/// Strips control characters from every string and bounds the depth.
pub fn sanitize(value: &Value, depth: usize) -> Value {
    if depth > MAX_DEPTH {
        return Value::Null;
    }
    match value {
        Value::String(s) => Value::String(clean_text(s, MAX_STRING)),
        Value::Array(a) => Value::Array(a.iter().map(|v| sanitize(v, depth + 1)).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (clean_text(k, 200), sanitize(v, depth + 1))).collect::<Map<_, _>>()),
        other => other.clone(),
    }
}

/// The current state of a skill: the last entry of `state.jsonl` with a string `state`.
pub fn current_state(dir: &Path) -> Option<String> {
    let file = std::fs::File::open(dir.join("state.jsonl")).ok()?;
    let mut text = String::new();
    file.take(MAX_FILE).read_to_string(&mut text).ok()?;
    text.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()?.get("state")?.as_str().map(|s| clean_text(s, 40)))
}

/// One row per skill: id, name, state, import time. Sorted by id; unreadable skills are skipped.
pub fn list(root: &Path) -> Vec<Value> {
    let mut rows = Vec::new();
    for name in dir_names(root) {
        if !is_sha256(&name) {
            continue;
        }
        let dir = root.join(&name);
        let Some(manifest) = read_json(&dir.join("manifest.json")) else { continue };
        let text = |k: &str| manifest.get(k).and_then(Value::as_str).map(|s| clean_text(s, 200));
        rows.push(json!({
            "input_sha256": name,
            "name": text("name"),
            "state": current_state(&dir),
            "imported_at": text("imported_at"),
        }));
        if rows.len() >= MAX_ROWS {
            break;
        }
    }
    rows
}

/// Checks a report against the schema's required fields and returns a sanitized copy.
pub fn check_report(value: &Value) -> Result<Value, SkillsError> {
    let bad = |m: String| SkillsError::OutputInvalid(m);
    let obj = value.as_object().ok_or_else(|| bad("the report is not an object".into()))?;
    if obj.get("schema").and_then(Value::as_str) != Some(REPORT_SCHEMA) {
        return Err(bad("the report has the wrong schema".into()));
    }
    if let Some(missing) = REPORT_REQUIRED.iter().find(|k| !obj.contains_key(**k)) {
        return Err(bad(format!("the report has no `{missing}`")));
    }
    if !obj.get("report_id").and_then(Value::as_str).is_some_and(is_report_id) || !obj.get("input_sha256").and_then(Value::as_str).is_some_and(is_sha256) {
        return Err(bad("the report has a bad id".into()));
    }
    if !obj.get("findings").is_some_and(Value::is_array) || !obj.get("incomplete").is_some_and(Value::is_boolean) {
        return Err(bad("the report has a bad `findings` or `incomplete`".into()));
    }
    Ok(sanitize(value, 0))
}

/// The newest stored report of a skill (`None` when there is none; broken files are skipped).
pub fn latest_report(dir: &Path) -> Option<Result<Value, SkillsError>> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join("reports"))
        .into_iter()
        .flatten()
        .filter_map(std::result::Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.strip_suffix(".json").is_some_and(is_report_id))
        .collect();
    names.sort();
    names.iter().rev().find_map(|n| read_json(&dir.join("reports").join(n)).map(|v| check_report(&v)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn skill(root: &Path, id: &str, name: &str, states: &[&str]) -> PathBuf {
        let d = root.join(id);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("manifest.json"), json!({"name": name, "imported_at": "2026-12-12T00:00:00Z"}).to_string()).unwrap();
        let lines: Vec<String> = states.iter().map(|s| json!({"state": s}).to_string()).collect();
        std::fs::write(d.join("state.jsonl"), lines.join("\n")).unwrap();
        d
    }

    fn report(id: &str, rid: &str) -> Value {
        let mut m = Map::new();
        for k in REPORT_REQUIRED {
            m.insert(k.into(), Value::Null);
        }
        m.insert("schema".into(), REPORT_SCHEMA.into());
        m.insert("report_id".into(), rid.into());
        m.insert("input_sha256".into(), id.into());
        m.insert("findings".into(), json!([]));
        m.insert("incomplete".into(), false.into());
        m.insert("notes".into(), "a\u{1b}[31mb".into());
        Value::Object(m)
    }

    #[test]
    fn lists_skills_and_their_last_state() {
        let t = tempfile::tempdir().unwrap();
        skill(t.path(), ID, "demo\u{7}", &["imported", "validated"]);
        std::fs::create_dir(t.path().join("not-a-skill")).unwrap();
        let rows = list(t.path());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["state"], "validated");
        assert_eq!(rows[0]["name"], "demo");
        assert!(list(&t.path().join("missing")).is_empty());
    }

    #[test]
    fn resolves_ids_and_prefixes() {
        let t = tempfile::tempdir().unwrap();
        skill(t.path(), ID, "a", &["imported"]);
        assert!(resolve_id(t.path(), ID).is_ok());
        assert!(resolve_id(t.path(), &ID[..8]).is_ok());
        assert_eq!(resolve_id(t.path(), "deadbeef").unwrap_err().code(), "SKILL_NOT_FOUND");
        for bad in ["", "abc", "../../etc", "ABCDEF12", &"a".repeat(65)] {
            assert_eq!(resolve_id(t.path(), bad).unwrap_err().code(), "SKILL_INVALID_ID", "{bad}");
        }
        let other = format!("{}{}", &ID[..8], "f".repeat(56));
        skill(t.path(), &other, "b", &["imported"]);
        assert_eq!(resolve_id(t.path(), &ID[..8]).unwrap_err().code(), "SKILL_INVALID_ID");
    }

    #[test]
    fn newest_report_is_checked_and_sanitized() {
        let t = tempfile::tempdir().unwrap();
        let d = skill(t.path(), ID, "a", &["imported"]);
        assert!(latest_report(&d).is_none());
        std::fs::create_dir(d.join("reports")).unwrap();
        let old = "r20261201T000000Z-aaaaaa";
        let new = "r20261212T000000Z-bbbbbb";
        std::fs::write(d.join("reports").join(format!("{old}.json")), report(ID, old).to_string()).unwrap();
        std::fs::write(d.join("reports").join(format!("{new}.json")), report(ID, new).to_string()).unwrap();
        std::fs::write(d.join("reports").join("evil.json"), "{}").unwrap();
        let r = latest_report(&d).unwrap().unwrap();
        assert_eq!(r["report_id"], new);
        assert_eq!(r["notes"], "a[31mb");
    }

    #[test]
    fn a_report_that_breaks_the_schema_is_refused() {
        let mut r = report(ID, "r20261212T000000Z-bbbbbb");
        r.as_object_mut().unwrap().remove("gate");
        assert!(check_report(&r).is_err());
        let mut r = report(ID, "../x");
        assert!(check_report(&r).is_err());
        r = report(ID, "r20261212T000000Z-bbbbbb");
        r["schema"] = "other".into();
        assert!(check_report(&r).is_err());
        assert!(check_report(&json!([])).is_err());
    }
}
