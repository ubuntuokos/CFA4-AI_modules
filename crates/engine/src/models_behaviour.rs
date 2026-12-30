//! The claimed refusal behaviour of installed models (CFA4-LOCALLY-UNCENSORED-ADAPTATION-001,
//! phase LU-1).
//!
//! | command | what it does |
//! |---|---|
//! | `models.behaviour.set` (`human_only`) | the user says how a recorded model behaves (`unknown`, `standard`, `low_restriction`, `refusal_modified`) |
//!
//! The labels live in the preferences (and in the database when there is one), per model,
//! revision and weights hash. A `low_restriction` or `refusal_modified` model is never picked by
//! CFA4 on its own: only the user's `models.capability.choose` puts it to use, and only a person
//! can make that choice. The label grants no right: an agent working with such a model needs the
//! same approvals as with any other.

use std::collections::BTreeMap;

use cfa4_ai_model_registry::route::canonical_capability;
use cfa4_ai_models::{Behaviour, BehaviourLabel, ClaimSource, ModelId, ModelRecord};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::{EngineError, Result, Session};

/// Most labelled weight files the preferences keep.
const MAX_LABELS: usize = 4096;

/// The label of one weight file of one model revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedBehaviour {
    pub model: String,
    pub revision: String,
    pub weight_sha256: String,
    pub label: BehaviourLabel,
}

/// Adds one label. The user's own statement is never replaced by a publisher's claim, and a
/// publisher's claim never makes a restricted model unrestricted. `false`: the list is full.
pub(crate) fn keep(list: &mut Vec<SavedBehaviour>, new: SavedBehaviour) -> bool {
    let same = list.iter_mut().find(|e| e.model == new.model && e.revision == new.revision && e.weight_sha256 == new.weight_sha256);
    if let Some(old) = same {
        let loosens = old.label.behaviour.needs_choice() && !new.label.behaviour.needs_choice();
        if new.label.source == ClaimSource::User || (old.label.source != ClaimSource::User && !loosens) {
            *old = new;
        }
        return true;
    }
    if list.len() >= MAX_LABELS {
        return false;
    }
    list.push(new);
    true
}

/// Keeps the label a record carries. A record that does not come from the user's own gesture can
/// only speak for the publisher.
pub(crate) fn remember(s: &mut Session, rec: &ModelRecord) -> Result<()> {
    let Some(label) = &rec.behaviour else { return Ok(()) };
    let mut label = label.clone();
    if !s.human_gesture {
        label.source = ClaimSource::Publisher;
    }
    let mut prefs = s.prefs.clone();
    for a in &rec.artifacts {
        let entry = SavedBehaviour {
            model: rec.id.as_str().to_owned(),
            revision: rec.revision.as_str().to_owned(),
            weight_sha256: a.sha256.as_str().to_owned(),
            label: label.clone(),
        };
        if !keep(&mut prefs.model_behaviours, entry) {
            return Err(EngineError::Other("too many labelled models".into()));
        }
    }
    s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))
}

/// The weights of a model revision, as the labels and the database know them.
fn weights_of(s: &Session, model: &str, revision: &str) -> Vec<String> {
    let mut hashes: Vec<String> =
        s.prefs.model_behaviours.iter().filter(|e| e.model == model && e.revision == revision).map(|e| e.weight_sha256.clone()).collect();
    if let Some(journal) = &s.model_journal
        && let Ok(models) = journal.list()
    {
        for m in models.iter().filter(|m| m.id == model && m.revision == revision) {
            hashes.extend(m.files.iter().map(|f| f.sha256.to_ascii_lowercase()));
        }
    }
    hashes.sort();
    hashes.dedup();
    hashes
}

/// The strictest label per weights hash.
pub(crate) fn by_weight(s: &Session) -> BTreeMap<String, Behaviour> {
    let mut out = BTreeMap::new();
    for e in &s.prefs.model_behaviours {
        let b = out.entry(e.weight_sha256.clone()).or_insert(Behaviour::Unknown);
        *b = (*b).max(e.label.behaviour);
    }
    out
}

/// The label of a model revision: the strictest among its own entries.
pub(crate) fn label_of(s: &Session, model: &str, revision: &str) -> Option<BehaviourLabel> {
    s.prefs.model_behaviours.iter().filter(|e| e.model == model && e.revision == revision).map(|e| &e.label).max_by_key(|l| l.behaviour).cloned()
}

/// Whether the model may only be used when the user chose it: by its own label, or because one of
/// its weight files is labelled under another name.
pub(crate) fn needs_choice(s: &Session, model: &str, revision: &str) -> bool {
    if s.prefs.model_behaviours.is_empty() {
        return false;
    }
    if label_of(s, model, revision).is_some_and(|l| l.behaviour.needs_choice()) {
        return true;
    }
    let labels = by_weight(s);
    weights_of(s, model, revision).iter().any(|h| labels.get(h).is_some_and(|b| b.needs_choice()))
}

/// The weights of the model the user chose for a capability (canonical id), when labels exist.
pub(crate) fn chosen_weights(s: &Session, capability: &str) -> Vec<String> {
    if s.prefs.model_behaviours.is_empty() {
        return Vec::new();
    }
    let choice = s.prefs.model_choices.iter().find(|(c, _)| canonical_capability(c) == capability).map(|(_, m)| m);
    choice.map_or_else(Vec::new, |m| weights_of(s, &m.model, &m.revision))
}

/// Puts `behaviour` (and `behaviourSource`, `baseModel`) into one model row of a command answer.
pub(crate) fn annotate(s: &Session, row: &mut Map<String, Value>, model: &str, revision: &str) {
    let label = label_of(s, model, revision);
    row.insert("behaviour".into(), json!(label.as_ref().map_or(Behaviour::Unknown, |l| l.behaviour).name()));
    if let Some(label) = label {
        row.insert("behaviourSource".into(), json!(label.source.name()));
        if let Some(base) = label.base_model {
            row.insert("baseModel".into(), json!(base.as_str()));
        }
    }
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.behaviour.set";
    let text = |k: &str| str_p(p, k).filter(|v| !v.is_empty() && v.len() <= 128).ok_or_else(|| bad(C, format!("`{k}` must be 1 to 128 bytes")));
    let (model, revision) = (text("model")?.to_owned(), text("revision")?.to_owned());
    let behaviour =
        Behaviour::parse(text("behaviour")?).ok_or_else(|| bad(C, "`behaviour` is `unknown`, `standard`, `low_restriction` or `refusal_modified`"))?;
    let base_model = match p.get("baseModel") {
        None | Some(Value::Null) => label_of(s, &model, &revision).and_then(|l| l.base_model),
        Some(_) => Some(ModelId::new(text("baseModel")?).map_err(|e| bad(C, e.to_string()))?),
    };
    let weights = weights_of(s, &model, &revision);
    if weights.is_empty() {
        return Err(bad(C, format!("`{model}@{revision}` is not a recorded model")));
    }
    let label = BehaviourLabel { behaviour, source: ClaimSource::User, base_model };
    let mut prefs = s.prefs.clone();
    for weight_sha256 in weights {
        if !keep(&mut prefs.model_behaviours, SavedBehaviour { model: model.clone(), revision: revision.clone(), weight_sha256, label: label.clone() }) {
            return Err(bad(C, "too many labelled models"));
        }
    }
    s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    if let Some(j) = &s.model_journal {
        j.labelled(&model, &revision, &label);
    }
    let mut row = Map::new();
    row.insert("model".into(), json!(model));
    row.insert("revision".into(), json!(revision));
    annotate(s, &mut row, &model, &revision);
    Ok(Value::Object(row))
}

pub fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "models.behaviour.set",
        label: "Set Model Behaviour Label (human only)",
        menu: &[],
        shortcut: None,
        params: r#"{"model":string,"revision":string,"behaviour":string,"baseModel":string?}"#,
        enabled: always,
        run: set,
        journal: false,
    }]
}
