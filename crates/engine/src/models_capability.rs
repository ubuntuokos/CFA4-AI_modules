//! The capability choice of the model manager (CFA4-NVIDIA-BUILD-MODEL-MANAGER-001 plan 1.7, 6h, E5c).
//!
//! | command | what it does |
//! |---|---|
//! | `models.capability.list` | the models the database links to a capability (every revision its own entry) and the user's choice; without `capability` only the choices |
//! | `models.capability.choose` | the user picks one revision of one model for a capability (`model: null` clears it); the choice is kept in the preferences |
//!
//! Neither command is `human_only`, with one exception: only a person can choose a
//! `low_restriction` or `refusal_modified` model (`models_behaviour`). Neither downloads or runs a
//! model, and the choice is not a database schema: it lives in the preferences and stays across a
//! restart.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::{EngineError, Result, Session};

/// Most capabilities the preferences keep a choice for.
const MAX_CHOICES: usize = 256;
/// Longest capability id, model id or revision taken.
const MAX_NAME: usize = 128;

/// The model and revision the user chose for one capability.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChoice {
    pub model: String,
    pub revision: String,
}

fn name<'a>(p: &'a Value, k: &str, cmd: &str) -> Result<&'a str> {
    let v = str_p(p, k).ok_or_else(|| bad(cmd, format!("`{k}` is required")))?;
    if v.is_empty() || v.chars().count() > MAX_NAME || v.chars().any(char::is_control) {
        return Err(bad(cmd, format!("`{k}` must be 1 to {MAX_NAME} characters without control characters")));
    }
    Ok(v)
}

fn candidates(s: &Session, capability: &str, cmd: &str) -> Result<Vec<crate::models::InstalledModel>> {
    let j = s.model_journal.as_ref().ok_or_else(|| bad(cmd, "there is no model database"))?;
    j.for_capability(capability).map_err(|e| bad(cmd, e))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.capability.list";
    let choices = &s.prefs.model_choices;
    let Some(_) = p.get("capability").filter(|v| !v.is_null()) else {
        return Ok(json!({"choices": choices}));
    };
    let capability = name(p, "capability", C)?;
    let chosen = choices.get(capability).cloned();
    let Some(j) = &s.model_journal else {
        return Ok(json!({"database": false, "capability": capability, "chosen": chosen, "models": []}));
    };
    let models = j.for_capability(capability).map_err(|e| bad(C, e))?;
    let marked: Vec<Value> = models
        .iter()
        .map(|m| {
            let is_chosen = chosen.as_ref().is_some_and(|c| c.model == m.id && c.revision == m.revision);
            let mut row = serde_json::Map::new();
            for (k, v) in
                [("id", json!(m.id)), ("family", json!(m.family)), ("revision", json!(m.revision)), ("state", json!(m.state)), ("chosen", json!(is_chosen))]
            {
                row.insert(k.to_owned(), v);
            }
            crate::models_behaviour::annotate(s, &mut row, &m.id, &m.revision);
            Value::Object(row)
        })
        .collect();
    Ok(json!({"database": true, "capability": capability, "chosen": chosen, "models": marked}))
}

fn choose(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.capability.choose";
    let capability = name(p, "capability", C)?.to_owned();
    let mut prefs = s.prefs.clone();
    if p.get("model").is_some_and(Value::is_null) {
        prefs.model_choices.remove(&capability);
    } else {
        let model = name(p, "model", C)?.to_owned();
        let revision = name(p, "revision", C)?.to_owned();
        let found = candidates(s, &capability, C)?.into_iter().find(|m| m.id == model && m.revision == revision);
        let Some(found) = found else {
            return Err(bad(C, format!("`{model}@{revision}` is not a model of `{capability}` in the database")));
        };
        if found.state != "installed" {
            return Err(bad(C, format!("`{model}@{revision}` is `{}`, not installed", found.state)));
        }
        if !s.human_gesture && crate::models_behaviour::needs_choice(s, &model, &revision) {
            return Err(EngineError::HumanOnly(C.to_owned()));
        }
        if prefs.model_choices.len() >= MAX_CHOICES && !prefs.model_choices.contains_key(&capability) {
            return Err(bad(C, "too many capabilities with a choice"));
        }
        prefs.model_choices.insert(capability.clone(), ModelChoice { model, revision });
    }
    let chosen = prefs.model_choices.get(&capability).cloned();
    s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    Ok(json!({"capability": capability, "chosen": chosen}))
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        q("models.capability.list", "Models of a Capability", r#"{"capability":string?}"#, list),
        q("models.capability.choose", "Choose Model for a Capability", r#"{"capability":string,"model":string|null,"revision":string?}"#, choose),
    ]
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use crate::Session;
    use crate::models::{InstalledModel, ModelJournal, SavedAcceptance};

    struct Db;

    fn model(id: &str, revision: &str, state: &str) -> InstalledModel {
        InstalledModel { id: id.into(), family: "whisper".into(), revision: revision.into(), state: state.into(), files: Vec::new() }
    }

    impl ModelJournal for Db {
        fn store_chosen(&self, _: &str) {}
        fn accepted(&self, _: &SavedAcceptance) {}
        fn imported(&self, _: &cfa4_ai_models::ModelRecord, _: &str) {}
        fn moved(&self, _: &str, _: &str, _: &str) {}
        fn list(&self) -> Result<Vec<InstalledModel>, String> {
            Ok(Vec::new())
        }
        fn for_capability(&self, capability: &str) -> Result<Vec<InstalledModel>, String> {
            Ok(if capability == "transcribe" {
                vec![model("a/whisper", "v1", "installed"), model("a/whisper", "v2", "installed"), model("b/other", "v1", "quarantined")]
            } else {
                Vec::new()
            })
        }
    }

    fn session() -> Session {
        Session { model_journal: Some(Arc::new(Db)), ..Default::default() }
    }

    #[test]
    fn it_chooses_among_several_revisions_and_lists_the_choice() {
        let mut s = session();
        let l = s.execute("models.capability.list", json!({"capability": "transcribe"})).unwrap();
        assert_eq!(l["models"].as_array().unwrap().len(), 3, "every revision is its own entry");
        assert!(l["chosen"].is_null());
        s.execute("models.capability.choose", json!({"capability": "transcribe", "model": "a/whisper", "revision": "v1"})).unwrap();
        s.execute("models.capability.choose", json!({"capability": "transcribe", "model": "a/whisper", "revision": "v2"})).unwrap();
        let l = s.execute("models.capability.list", json!({"capability": "transcribe"})).unwrap();
        assert_eq!(l["chosen"], json!({"model": "a/whisper", "revision": "v2"}));
        let marked: Vec<_> = l["models"].as_array().unwrap().iter().filter(|m| m["chosen"] == true).map(|m| m["revision"].clone()).collect();
        assert_eq!(marked, [json!("v2")]);
        // without a capability only the choices are listed
        let all = s.execute("models.capability.list", json!({})).unwrap();
        assert_eq!(all["choices"]["transcribe"]["revision"], "v2");
        // `model: null` clears it
        s.execute("models.capability.choose", json!({"capability": "transcribe", "model": null})).unwrap();
        assert!(s.prefs.model_choices.is_empty());
    }

    #[test]
    fn a_missing_or_not_installed_model_is_an_error_and_changes_nothing() {
        let mut s = session();
        let before = s.prefs.model_choices.clone();
        for p in [
            json!({"capability": "transcribe", "model": "a/whisper", "revision": "v9"}),
            json!({"capability": "transcribe", "model": "nope/none", "revision": "v1"}),
            json!({"capability": "transcribe", "model": "b/other", "revision": "v1"}),
            json!({"capability": "embed", "model": "a/whisper", "revision": "v1"}),
            json!({"capability": "transcribe", "model": "a/whisper"}),
            json!({"capability": "", "model": "a/whisper", "revision": "v1"}),
            json!({"capability": "transcribe", "model": 5, "revision": "v1"}),
        ] {
            assert!(s.execute("models.capability.choose", p.clone()).is_err(), "{p}");
        }
        assert_eq!(s.prefs.model_choices, before);
        // no database: the list says so, the choice is refused
        let mut bare = Session::default();
        assert_eq!(bare.execute("models.capability.list", json!({"capability": "transcribe"})).unwrap()["database"], false);
        assert!(bare.execute("models.capability.choose", json!({"capability": "transcribe", "model": "a/whisper", "revision": "v1"})).is_err());
    }

    #[test]
    fn the_choice_stays_across_a_restart() {
        let mut s = session();
        s.execute("models.capability.choose", json!({"capability": "transcribe", "model": "a/whisper", "revision": "v1"})).unwrap();
        let saved = serde_json::to_string(&s.prefs).unwrap();
        let back: crate::autosave::Preferences = serde_json::from_str(&saved).unwrap();
        assert_eq!(back.model_choices, s.prefs.model_choices);
        // preferences written before this command existed still load
        let mut v: serde_json::Value = serde_json::from_str(&saved).unwrap();
        v.as_object_mut().unwrap().remove("model_choices");
        v.as_object_mut().unwrap().remove("modelChoices");
        let old: crate::autosave::Preferences = serde_json::from_value(v).unwrap();
        assert!(old.model_choices.is_empty());
    }
}
