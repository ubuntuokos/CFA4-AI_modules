//! The database copy of the model manager's state, through a fake journal (plan §12.3).

use std::sync::{Arc, Mutex};

use cfa4_ai_models::{Acceptance, ModelRecord, Scope};
use serde_json::json;

use crate::Session;
use crate::models::{InstalledModel, ModelChange, ModelJournal, SavedAcceptance, SavedModels, attach_journal};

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
    fn history(&self) -> Result<Vec<ModelChange>, String> {
        Ok(vec![ModelChange { id: "a/b@v1".into(), from_state: None, to_state: "installed".into(), reason: String::new(), at: 5 }])
    }
    fn list(&self) -> Result<Vec<InstalledModel>, String> {
        Ok(vec![InstalledModel { id: "a/b".into(), family: "f".into(), revision: "v1".into(), state: "installed".into(), files: Vec::new() }])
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
    let db = SavedModels { stores: vec!["/both".into(), "/only/db".into()], acceptances: vec![saved("b/db")] };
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
fn the_history_comes_from_the_database_only() {
    let mut s = Session::default();
    let none = s.execute("models.history", json!({})).unwrap();
    assert_eq!(none, json!({"database": false, "events": []}));
    attach_journal(&mut s, Arc::new(Fake::default()), SavedModels::default()).unwrap();
    let some = s.execute("models.history", json!({})).unwrap();
    assert_eq!(some["events"][0], json!({"id": "a/b@v1", "fromState": null, "toState": "installed", "reason": "", "at": 5}));
}
