//! SM-D (13.8): only an approved, unchanged skill can be loaded.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use cfa4_skills::load::{MAX_SKILL_MD, load};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const RID: &str = "r20261228T000000Z-abcdef";

fn hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// The id `skillqa/intake.py` gives: sha256 over `path\0sha256\n`, paths sorted by bytes.
fn id_of(files: &[(&str, &[u8])]) -> String {
    let mut sorted = files.to_vec();
    sorted.sort_by_key(|(p, _)| p.as_bytes().to_vec());
    hex(sorted.iter().map(|(p, d)| format!("{p}\0{}\n", hex(d))).collect::<String>().as_bytes())
}

fn states(dir: &Path, entries: &[Value]) {
    std::fs::write(dir.join("state.jsonl"), entries.iter().map(|e| format!("{e}\n")).collect::<String>()).unwrap();
}

fn activated() -> Vec<Value> {
    vec![json!({"state": "approved", "gate": "PASS", "actor_kind": "agent"}), json!({"state": "active", "actor_kind": "os_user"})]
}

fn report(dir: &Path, id: &str) {
    let mut r = json!({"schema": "cfa4.skillqa.report/1", "report_id": RID, "input_sha256": id, "findings": [], "incomplete": false, "gate": "PASS"});
    for k in ["origin", "created_at", "policy_version", "rules_version", "scanner", "coverage", "mandatory_checks", "review", "harness", "state", "notes"] {
        r[k] = Value::Null;
    }
    std::fs::create_dir_all(dir.join("reports")).unwrap();
    std::fs::write(dir.join("reports").join(format!("{RID}.json")), r.to_string()).unwrap();
}

/// An active, reported skill with these files.
fn skill(root: &Path, files: &[(&str, &[u8])]) -> (String, PathBuf) {
    let id = id_of(files);
    let dir = root.join(&id);
    for (path, data) in files {
        let dest = dir.join("source").join(path);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(dest, data).unwrap();
    }
    std::fs::write(dir.join("manifest.json"), "{}").unwrap();
    states(&dir, &activated());
    report(&dir, &id);
    (id, dir)
}

const MD: &[u8] = b"---\nname: demo\n---\n# Demo\n\tstep\x1b[31m\xe2\x80\xae one\r\n";
const FILES: [(&str, &[u8]); 3] = [("SKILL.md", MD), ("scripts/run.sh", b"echo hi\n"), ("a-b/c", b"x")];

fn code(root: &Path, id: &str) -> String {
    load(root, id).unwrap_err().code().to_string()
}

#[test]
fn an_approved_skill_gives_its_text_and_identifiers_only() {
    let t = tempfile::tempdir().unwrap();
    let (id, _) = skill(t.path(), &FILES);
    let loaded = load(t.path(), &id).unwrap();
    assert_eq!((loaded.input_sha256, loaded.report_id.as_str()), (id, RID));
    assert_eq!(loaded.text, "---\nname: demo\n---\n# Demo\n\tstep[31m one\n");
}

#[test]
fn quarantined_blocked_disabled_or_overridden_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let (id, dir) = skill(t.path(), &FILES);
    for state in ["quarantined", "blocked", "disabled", "approved", "review"] {
        let mut s = activated();
        s.push(json!({"state": state}));
        states(&dir, &s);
        assert_eq!(code(t.path(), &id), "SKILL_NOT_ACCEPTED", "{state}");
    }
    let mut overridden = activated();
    overridden[1]["override_reason"] = "because".into();
    states(&dir, &overridden);
    assert_eq!(code(t.path(), &id), "SKILL_NOT_ACCEPTED");
}

#[test]
fn changed_content_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let (id, dir) = skill(t.path(), &FILES);
    let source = dir.join("source");
    for (path, data) in [("SKILL.md", &b"other"[..]), ("scripts/run.sh", b"rm -rf /"), ("extra", b"new")] {
        let original = std::fs::read(source.join(path)).ok();
        std::fs::write(source.join(path), data).unwrap();
        assert_eq!(code(t.path(), &id), "SKILL_CONTENT_CHANGED", "{path}");
        match original {
            Some(o) => std::fs::write(source.join(path), o).unwrap(),
            None => std::fs::remove_file(source.join(path)).unwrap(),
        }
    }
    assert!(load(t.path(), &id).is_ok());
    // a link with the same content is still refused
    std::fs::rename(source.join("SKILL.md"), t.path().join("moved")).unwrap();
    std::os::unix::fs::symlink(t.path().join("moved"), source.join("SKILL.md")).unwrap();
    assert_eq!(code(t.path(), &id), "SKILL_CONTENT_CHANGED");
}

#[test]
fn missing_report_large_or_binary_text_and_unknown_ids_are_refused() {
    let t = tempfile::tempdir().unwrap();
    let (id, dir) = skill(t.path(), &FILES);
    std::fs::remove_dir_all(dir.join("reports")).unwrap();
    assert_eq!(code(t.path(), &id), "SKILL_REPORT_MISSING");

    let big = vec![b'a'; MAX_SKILL_MD + 1];
    let (id, _) = skill(t.path(), &[("SKILL.md", &big)]);
    assert_eq!(code(t.path(), &id), "SKILL_TOO_LARGE");
    let (id, _) = skill(t.path(), &[("SKILL.md", b"\xff\xfe")]);
    assert_eq!(code(t.path(), &id), "SKILL_CONTENT_INVALID");

    assert_eq!(code(t.path(), &"f".repeat(64)), "SKILL_NOT_FOUND");
    assert_eq!(code(t.path(), "../x"), "SKILL_INVALID_ID");
}
