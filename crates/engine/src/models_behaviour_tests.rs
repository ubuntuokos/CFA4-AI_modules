//! CFA4-LOCALLY-UNCENSORED-ADAPTATION-001 LU-AC-03 and 04: who may put a restricted model to use.

use std::sync::{Arc, Mutex};

use cfa4_ai_models::{Behaviour, BehaviourLabel, ClaimSource};
use serde_json::json;

use crate::models::{InstalledFile, InstalledModel, ModelJournal, SavedAcceptance};
use crate::models_behaviour::{SavedBehaviour, keep};
use crate::{EngineError, Session};

const SHA: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const CHOOSE: &str = "models.capability.choose";

#[derive(Default)]
struct Db(Mutex<Vec<String>>);

impl ModelJournal for Db {
    fn store_chosen(&self, _: &str) {}
    fn accepted(&self, _: &SavedAcceptance) {}
    fn imported(&self, _: &cfa4_ai_models::ModelRecord, _: &str) {}
    fn moved(&self, _: &str, _: &str, _: &str) {}
    fn labelled(&self, model: &str, _: &str, label: &BehaviourLabel) {
        self.0.lock().unwrap().push(format!("{model} {} {}", label.behaviour.name(), label.source.name()));
    }
    fn list(&self) -> Result<Vec<InstalledModel>, String> {
        let files = vec![InstalledFile { sha256: SHA.into(), file_name: "w.gguf".into(), size_bytes: 1, stores: Vec::new() }];
        Ok(vec![InstalledModel { id: "a/modified".into(), family: "x".into(), revision: "v1".into(), state: "installed".into(), files }])
    }
    fn for_capability(&self, _: &str) -> Result<Vec<InstalledModel>, String> {
        self.list()
    }
}

fn label(behaviour: Behaviour, source: ClaimSource) -> SavedBehaviour {
    let label = BehaviourLabel { behaviour, source, base_model: None };
    SavedBehaviour { model: "a/modified".into(), revision: "v1".into(), weight_sha256: SHA.into(), label }
}

fn session() -> (Session, Arc<Db>) {
    let db = Arc::new(Db::default());
    let mut s = Session { model_journal: Some(db.clone()), ..Default::default() };
    s.prefs.model_behaviours = vec![label(Behaviour::RefusalModified, ClaimSource::Publisher)];
    (s, db)
}

fn choice() -> serde_json::Value {
    json!({"capability": "llm", "model": "a/modified", "revision": "v1"})
}

#[test]
fn only_a_person_chooses_a_restricted_model() {
    let (mut s, _) = session();
    assert!(matches!(s.execute(CHOOSE, choice()), Err(EngineError::HumanOnly(_))));
    let tool = crate::ai_tools::run(&mut s, CHOOSE, &choice(), true);
    assert!(!tool.ok, "an approved agent call is still refused");
    assert!(s.prefs.model_choices.is_empty());
    s.execute_human(CHOOSE, choice()).unwrap();
    assert_eq!(s.prefs.model_choices["llm"].model, "a/modified");
    let listed = s.execute("models.capability.list", json!({"capability": "llm"})).unwrap();
    assert_eq!(listed["models"][0]["behaviour"], "refusal_modified");
    assert_eq!(listed["models"][0]["behaviourSource"], "publisher");
}

#[test]
fn neither_a_command_nor_the_preferences_loosen_the_label() {
    let (mut s, db) = session();
    let relabel = json!({"model": "a/modified", "revision": "v1", "behaviour": "standard"});
    assert!(matches!(s.execute("models.behaviour.set", relabel.clone()), Err(EngineError::HumanOnly(_))));
    assert!(!crate::ai_tools::run(&mut s, "models.behaviour.set", &relabel, true).ok);
    let before = s.prefs.model_behaviours.clone();
    let _ = s.execute("prefs.set", json!({"key": "modelBehaviours", "value": []}));
    s.execute("prefs.reset", json!({})).unwrap();
    assert_eq!(s.prefs.model_behaviours, before);
    // the person can correct it, and the database hears of it
    let out = s.execute_human("models.behaviour.set", relabel).unwrap();
    assert_eq!((&out["behaviour"], &out["behaviourSource"]), (&json!("standard"), &json!("user")));
    assert_eq!(*db.0.lock().unwrap(), ["a/modified standard user"]);
    s.execute(CHOOSE, choice()).unwrap();
}

#[test]
fn a_publisher_claim_never_loosens_and_never_replaces_the_users_word() {
    let mut list = vec![label(Behaviour::RefusalModified, ClaimSource::Publisher)];
    assert!(keep(&mut list, label(Behaviour::Standard, ClaimSource::Publisher)));
    assert_eq!(list[0].label.behaviour, Behaviour::RefusalModified);
    assert!(keep(&mut list, label(Behaviour::Standard, ClaimSource::User)));
    assert!(keep(&mut list, label(Behaviour::LowRestriction, ClaimSource::Publisher)));
    assert_eq!((list.len(), list[0].label.behaviour), (1, Behaviour::Standard));
}
