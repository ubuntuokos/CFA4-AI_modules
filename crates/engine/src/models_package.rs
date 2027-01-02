//! Installed model folders (CFA4-MODEL-MANAGER-001 15.3/E.5–7, ST-5): handing one to a runner,
//! deleting a model and moving a folder as a whole. The files are handled by `cfa4_ai_models::view`;
//! here the models the database records decide what else still uses a file.

use std::collections::{BTreeMap, BTreeSet};

use cfa4_ai_models::view;
use cfa4_ai_models::{Sha256Hex, StoreLocation};
use serde_json::{Value, json};

use crate::commands::{bad, str_p};
use crate::models::{InstalledModel, index_p, model_err, open_store};
use crate::{EngineError, Result, Session};

fn hash_p(p: &Value, key: &str, cmd: &str) -> Result<Sha256Hex> {
    Sha256Hex::parse(str_p(p, key).unwrap_or("")).map_err(|e| model_err(cmd, e))
}

/// `models.package.view`: the folder with the original names, checked file by file. An error stops
/// a runner: not installed here, quarantined, or a file changed.
pub(crate) fn package_view(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.package.view";
    let digest = hash_p(p, "package", C)?;
    let store = open_store(s, index_p(p, "store", C)?, C)?;
    let path = view::open_for_runner(&store, &digest).map_err(|e| model_err(C, e))?;
    Ok(json!({"package": digest.as_str(), "path": path.to_string_lossy()}))
}

/// The files used by the recorded models other than `except`.
fn used_by(models: &[InstalledModel], except: &dyn Fn(&InstalledModel) -> bool) -> BTreeSet<String> {
    models.iter().filter(|m| m.state != "removed" && !except(m)).flat_map(|m| m.files.iter().map(|f| f.sha256.clone())).collect()
}

/// The package of `store` whose files are exactly the model's files.
pub(crate) fn package_of(store: &StoreLocation, model: &InstalledModel) -> Option<Sha256Hex> {
    let want: BTreeMap<&str, &str> = model.files.iter().map(|f| (f.file_name.as_str(), f.sha256.as_str())).collect();
    view::packages(store).into_iter().find(|d| {
        view::read_package(store, d)
            .is_ok_and(|m| m.files().len() == want.len() && m.files().iter().all(|f| want.get(f.file_name.as_str()) == Some(&f.sha256.as_str())))
    })
}

/// What deleting the model takes with it: its run approvals and the capabilities it was chosen for.
fn uses(s: &Session, key: &str) -> (Vec<String>, Vec<String>) {
    let choices = s.prefs.model_choices.iter().filter(|(_, c)| c.model == key).map(|(k, _)| k.clone()).collect();
    (s.prefs.model_run_approvals.modules_of(key), choices)
}

/// `models.removePlan`: shown to the user before `models.remove`. Reads only.
pub(crate) fn remove_plan(s: &mut Session, p: &Value) -> Result<Value> {
    let key = str_p(p, "key").ok_or_else(|| bad("models.removePlan", "`key` is required"))?;
    let (approvals, choices) = uses(s, key);
    Ok(json!({"key": key, "approvals": approvals, "choices": choices}))
}

fn forget(s: &mut Session, key: &str) -> Result<()> {
    let mut prefs = s.prefs.clone();
    prefs.model_run_approvals.forget_model(key);
    prefs.model_choices.retain(|_, c| c.model != key);
    s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))
}

/// A task that has not finished may be reading the model's files.
fn running(s: &Session) -> bool {
    s.jobs.iter().any(|j| j.result.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_none())
}

/// `models.remove` (`human_only`): the user deletes a model. A file another model or package uses
/// stays, and the model's run approvals and capability choices go with it. A recorded model needs
/// the database (without it nothing is known about other models); the engine's own models are
/// deleted from the models folder.
pub(crate) fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.remove";
    let key = str_p(p, "key").ok_or_else(|| bad(C, "`key` is required"))?.to_owned();
    if running(s) {
        return Err(bad(C, "a task is running and may use the model: try again when it has finished"));
    }
    if let Some((sub, names)) = crate::models_builtin::files_of(&key)? {
        let listed = match &s.model_journal {
            Some(j) => j.list().map_err(|e| bad(C, e))?,
            None => Vec::new(),
        };
        // a copy the user imported under the same id is deleted as a recorded model below
        if !listed.iter().any(|m| m.id == key && m.files.iter().any(|f| !f.stores.is_empty())) {
            let root = crate::transcript::models_dir().ok_or_else(|| bad(C, "there is no models folder"))?;
            let gone = crate::models_builtin::delete_files(&root, sub, &names, C)?;
            forget(s, &key)?;
            return Ok(json!({"key": key, "deletedFiles": gone}));
        }
    }
    let journal = s.model_journal.clone().ok_or_else(|| bad(C, "the list of installed models needs the database"))?;
    let models = journal.list().map_err(|e| bad(C, e))?;
    let model = models.iter().find(|m| m.id == key && m.state != "removed").ok_or_else(|| bad(C, "no such model"))?;
    let others = used_by(&models, &|m| m.id == key);
    let keep = |h: &Sha256Hex| others.contains(h.as_str());
    let roots: BTreeSet<&String> = model.files.iter().flat_map(|f| f.stores.iter()).collect();
    let mut gone = Vec::new();
    for root in roots {
        let index = s.prefs.model_stores.iter().position(|r| r == root).ok_or_else(|| bad(C, format!("store `{root}` is not one of yours")))?;
        let store = open_store(s, index, C)?;
        let deleted = if let Some(digest) = package_of(&store, model) {
            view::remove_package(&store, &digest, &keep).map_err(|e| model_err(C, e))?
        } else {
            let mut deleted = Vec::new();
            for f in &model.files {
                let hash = Sha256Hex::parse(&f.sha256).map_err(|e| model_err(C, e))?;
                if view::remove_file(&store, &hash, &keep).map_err(|e| model_err(C, e))? {
                    deleted.push(hash);
                }
            }
            deleted
        };
        let deleted: Vec<String> = deleted.iter().map(|h| h.as_str().to_owned()).collect();
        journal.removed(&key, &deleted, root);
        gone.extend(deleted);
    }
    forget(s, &key)?;
    Ok(json!({"key": key, "deletedFiles": gone.len()}))
}

/// The package part of `models.moveModel`: `None` when `hash` is neither a package of the source
/// nor a file of one. A file of a folder moves the whole folder; if several folders share it, the
/// package hash must say which.
pub(crate) fn move_if_package(s: &mut Session, hash: &Sha256Hex, from: &StoreLocation, to: &StoreLocation) -> Result<Option<Value>> {
    const C: &str = "models.moveModel";
    let journal = s.model_journal.clone();
    let mut digest = hash.clone();
    if view::read_package(from, hash).is_err() {
        let mut users = Vec::new();
        for d in view::packages(from) {
            if view::read_package(from, &d).map_err(|e| model_err(C, e))?.files().iter().any(|f| &f.sha256 == hash) {
                users.push(d);
            }
        }
        digest = match users.as_slice() {
            [] => return Ok(None),
            [one] => one.clone(),
            _ => return Err(bad(C, "several model folders share this file: give the package hash")),
        };
    }
    let hash = &digest;
    let models = match &journal {
        Some(j) => j.list().map_err(|e| bad(C, e))?,
        None => Vec::new(),
    };
    // files of single-file models stay in the source as well
    let others = used_by(&models, &|m| m.files.len() > 1);
    let moved = view::move_package(from, to, hash, &|h| others.contains(h.as_str())).map_err(|e| model_err(C, e))?;
    if let Some(j) = &journal {
        let (a, b) = (from.root().to_string_lossy(), to.root().to_string_lossy());
        for h in &moved.moved {
            j.moved(h.as_str(), &a, &b);
        }
        for h in &moved.copied {
            j.copied(h.as_str(), &b);
        }
    }
    Ok(Some(json!({"hash": hash.as_str(), "result": "package moved", "files": moved.moved.len() + moved.copied.len()})))
}
