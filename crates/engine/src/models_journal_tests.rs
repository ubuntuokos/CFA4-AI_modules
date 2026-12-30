//! The database copy of the model manager's state, through a fake journal (plan §12.3).

use std::sync::{Arc, Mutex};

use cfa4_ai_models::{Acceptance, ModelRecord, Scope};
use serde_json::json;

use crate::Session;
use crate::models::{InstalledModel, ModelEventRow, ModelJournal, SavedAcceptance, SavedModels, attach_journal};

#[derive(Default)]
struct Fake(Mutex<Vec<String>>);

impl Fake {
    fn push(&self, line: String) {
        self.0.lock().unwrap().push(line);
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

impl ModelJournal for Fake {
    fn store_chosen(&self, root: &str) {
        self.push(format!("store {root}"));
    }
    fn accepted(&self, a: &SavedAcceptance) {
        self.push(format!("accepted {}", a.model));
    }
    fn imported(&self, record: &ModelRecord, root: &str) {
        self.push(format!("imported {} {root}", record.id.as_str()));
    }
    fn moved(&self, sha256: &str, from_root: &str, to_root: &str) {
        self.push(format!("moved {sha256} {from_root} {to_root}"));
    }
    fn list(&self) -> Result<Vec<InstalledModel>, String> {
        Ok(vec![InstalledModel { id: "a/b".into(), family: "f".into(), revision: "v1".into(), state: "installed".into(), files: Vec::new() }])
    }
    fn events(&self, key: &str) -> Result<Vec<ModelEventRow>, String> {
        match key {
            "a/b@v1" => Ok(vec![
                ModelEventRow { from_state: None, to_state: "discovered".into(), reason: "catalogue".into(), at: 10 },
                ModelEventRow { from_state: Some("discovered".into()), to_state: "installed".into(), reason: "imported".into(), at: 20 },
            ]),
            _ => Err("unknown key".into()),
        }
    }
}

fn saved(model: &str) -> SavedAcceptance {
    SavedAcceptance {
        model: model.to_owned(),
        weight_sha256: "a".repeat(64),
        scope: Scope::Everywhere,
        acceptance: Acceptance { accepted_at: 1, warning: "shown".into() },
    }
}

#[test]
fn attaching_merges_both_ways_and_keeps_the_users_store_order() {
    let mut s = Session::default();
    let mut prefs = s.prefs.clone();
    prefs.model_stores = vec!["/only/here".into(), "/both".into()];
    assert!(prefs.model_acceptances.restore("a/local", &"a".repeat(64), Scope::Everywhere, saved("a/local").acceptance));
    s.set_prefs(prefs).unwrap();
    let journal = Arc::new(Fake::default());
    let db = SavedModels { stores: vec!["/both".into(), "/only/db".into()], acceptances: vec![saved("b/db")], behaviours: Vec::new() };
    attach_journal(&mut s, journal.clone(), db).unwrap();
    assert_eq!(s.prefs.model_stores, ["/only/here", "/both", "/only/db"]);
    assert_eq!(s.prefs.model_acceptances.iter().count(), 2);
    assert_eq!(journal.take(), ["store /only/here", "accepted a/local"]);
}

#[test]
fn choosing_a_store_is_written_once() {
    let dir = std::env::temp_dir().join(format!("cfa4-mm-journal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.canonicalize().unwrap().to_string_lossy().to_string();
    let mut s = Session::default();
    let journal = Arc::new(Fake::default());
    attach_journal(&mut s, journal.clone(), SavedModels::default()).unwrap();
    // needs free space beyond the margin; a full disk would refuse the store
    s.execute("models.chooseStore", json!({"path": root})).unwrap();
    s.execute("models.chooseStore", json!({"path": root})).unwrap();
    assert_eq!(journal.take(), [format!("store {root}")]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn installed_says_when_there_is_no_database() {
    let mut s = Session::default();
    let none = s.execute("models.installed", json!({})).unwrap();
    assert_eq!(none, json!({"database": false, "models": []}));
    attach_journal(&mut s, Arc::new(Fake::default()), SavedModels::default()).unwrap();
    let some = s.execute("models.installed", json!({})).unwrap();
    assert_eq!((&some["database"], &some["models"][0]["id"]), (&json!(true), &json!("a/b")));
}

#[test]
fn history_lists_the_state_changes_of_a_key_and_settings_reads_what_the_user_set() {
    let mut s = Session::default();
    // No database: empty and says so.
    let none = s.execute("models.history", json!({"key": "a/b@v1"})).unwrap();
    assert_eq!((none["database"].clone(), none["events"].as_array().map(Vec::len)), (json!(false), Some(0)));
    attach_journal(&mut s, Arc::new(Fake::default()), SavedModels::default()).unwrap();
    let h = s.execute("models.history", json!({"key": "a/b@v1"})).unwrap();
    assert_eq!(h["database"], true);
    assert_eq!(h["events"][0]["toState"], "discovered");
    assert_eq!(h["events"][1]["fromState"], "discovered");
    assert_eq!(h["events"][1]["at"], 20);
    assert!(s.execute("models.history", json!({"key": "nope"})).is_err());
    assert!(s.execute("models.history", json!({})).is_err());
    assert!(s.execute("models.history", json!({"key": ""})).is_err());
    // Settings: read only, mirrors the preferences.
    let mut prefs = s.prefs.clone();
    prefs.model_stores = vec!["/m".into()];
    assert!(prefs.model_acceptances.restore("a/local", &"a".repeat(64), Scope::Project("p".into()), saved("a/local").acceptance));
    s.set_prefs(prefs).unwrap();
    let set = s.execute("models.settings", json!({})).unwrap();
    assert_eq!(set["stores"], json!(["/m"]));
    assert_eq!(set["acceptances"][0]["scope"], json!({"project": "p"}));
    assert_eq!(set["choices"], json!([]));
    assert_eq!(set["runApprovals"], json!([]));
    let mut prefs = s.prefs.clone();
    prefs.model_run_approvals =
        serde_json::from_value(json!({"entries": [{"model": "a/local", "weight_sha256": "a".repeat(64), "module": "transcript.generate", "approved_at": 5}]}))
            .unwrap();
    s.set_prefs(prefs).unwrap();
    let set = s.execute("models.settings", json!({})).unwrap();
    assert_eq!(set["runApprovals"][0]["module"], "transcript.generate");
    assert_eq!(set["runApprovals"][0]["model"], "a/local");
}
