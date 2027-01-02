//! Deleting a model (CFA4-MODEL-MANAGER-001 1.6, 16.2/7, MM6-1).
//!
//! `models.remove` is `human_only`: it deletes the model's files from the user's stores (or, for a
//! built-in package, from its folder in the application's model folder), takes back its run
//! approvals and capability choices and marks the record `removed`. A file another model uses
//! stays, no link is followed, nothing outside those folders is touched, and a model a running job
//! works with is not deleted. `models.usage` only reads what a deletion would take back.

use std::collections::BTreeSet;
use std::path::{Component, Path};

use cfa4_ai_models::{ModelRecord, Sha256Hex, view};
use cfa4_tts as tts;
use serde_json::{Value, json};

use crate::commands::{bad, str_p};
use crate::models::{InstalledModel, model_err, open_store};
use crate::models_package::{package_of, used_by};
use crate::{EngineError, Result, Session};

/// One built-in package: its record, its folder under the model folder and its file names.
struct Builtin {
    record: ModelRecord,
    folder: &'static str,
    files: Vec<&'static str>,
}

fn builtins() -> Result<Vec<Builtin>> {
    let speech = |m: &'static cfa4_speech::models::ModelInfo, record| Builtin { record, folder: m.id, files: m.files.iter().map(|f| f.name).collect() };
    let mut out = Vec::new();
    for m in cfa4_speech::models::catalogue() {
        out.push(speech(m, crate::models_builtin::whisper_record(m)?));
    }
    out.push(speech(&cfa4_speech::vad::silero::MODEL, crate::silence::vad_record()?));
    out.push(Builtin {
        record: crate::narration::package_record()?,
        folder: tts::catalog::PACKAGE_ID,
        files: tts::catalog::FILES.iter().map(|f| f.name).collect(),
    });
    Ok(out)
}

fn key_p<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    str_p(p, "key").ok_or_else(|| bad(cmd, "`key` is required"))
}

/// `models.usage`: the modules allowed to run the model and the capabilities it is chosen for.
pub(crate) fn usage(s: &mut Session, p: &Value) -> Result<Value> {
    let key = key_p(p, "models.usage")?;
    let modules: BTreeSet<&str> = s.prefs.model_run_approvals.iter().filter(|a| a.model == key).map(|a| a.module.as_str()).collect();
    let capabilities: Vec<&String> = s.prefs.model_choices.iter().filter(|(_, c)| c.model == key).map(|(k, _)| k).collect();
    Ok(json!({"key": key, "modules": modules, "capabilities": capabilities}))
}

fn running(s: &Session, key: &str) -> bool {
    s.model_jobs
        .iter()
        .filter(|(_, k)| k == key)
        .any(|(id, _)| s.jobs.iter().any(|j| j.id == *id && j.result.lock().unwrap_or_else(|e| e.into_inner()).is_none()))
}

/// Takes back the run approvals and the capability choices of the model.
fn forget(s: &mut Session, key: &str) -> Result<()> {
    let mut prefs = s.prefs.clone();
    let modules = prefs.model_run_approvals.remove_model(key);
    let chosen = prefs.model_choices.len();
    prefs.model_choices.retain(|_, c| c.model != key);
    if !modules.is_empty() || chosen != prefs.model_choices.len() {
        s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    }
    Ok(())
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Deletes `files` of the folder `dir`, then the folders that became empty. A linked folder is
/// refused before anything is deleted; a linked file loses the link, not its target.
fn delete_folder(dir: &Path, files: &[&str]) -> std::result::Result<usize, String> {
    let mut folders = BTreeSet::new();
    folders.insert(dir.to_path_buf());
    for name in files {
        let mut path = dir.to_path_buf();
        for part in Path::new(name).parent().into_iter().flat_map(Path::components) {
            let Component::Normal(part) = part else { return Err(format!("`{name}` is not a plain file name")) };
            path.push(part);
            folders.insert(path.clone());
        }
        if !matches!(Path::new(name).components().next_back(), Some(Component::Normal(_))) {
            return Err(format!("`{name}` is not a plain file name"));
        }
    }
    if let Some(linked) = folders.iter().find(|p| is_link(p)) {
        return Err(format!("`{}` is a link: delete the model's files by hand", linked.display()));
    }
    let mut gone = 0;
    for name in files {
        match std::fs::remove_file(dir.join(name)) {
            Ok(()) => gone += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{name}: {e}")),
        }
    }
    // deepest first; a folder with something else in it stays
    for folder in folders.iter().rev() {
        let _ = std::fs::remove_dir(folder);
    }
    Ok(gone)
}

fn remove_builtin(s: &mut Session, b: &Builtin, base: &Path) -> Result<Value> {
    const C: &str = "models.remove";
    let key = b.record.id.as_str();
    forget(s, key)?;
    let gone = delete_folder(&base.join(b.folder), &b.files).map_err(|e| bad(C, e))?;
    if let Some(j) = &s.model_journal {
        j.retired(key);
    }
    Ok(json!({"key": key, "deletedFiles": gone}))
}

/// `models.remove`: the user deletes a model. Without the database nothing is known about the
/// other imported models, so only a built-in package can be deleted.
pub(crate) fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.remove";
    let key = key_p(p, C)?.to_owned();
    if running(s, &key) {
        return Err(bad(C, "MODEL_IN_USE: a running job works with this model; wait for it or cancel it"));
    }
    // an imported model may carry a built-in model's id: what lies in a store is deleted from there
    let stored = s
        .model_journal
        .as_ref()
        .and_then(|j| j.list().ok())
        .is_some_and(|all| all.iter().any(|m| m.id == key && m.state != "removed" && m.files.iter().any(|f| !f.stores.is_empty())));
    if !stored && let Some(b) = builtins()?.into_iter().find(|b| b.record.id.as_str() == key) {
        let base = crate::transcript::models_dir().ok_or_else(|| bad(C, "no data directory for models"))?;
        return remove_builtin(s, &b, &base);
    }
    let journal = s.model_journal.clone().ok_or_else(|| bad(C, "the list of installed models needs the database"))?;
    let models = journal.list().map_err(|e| bad(C, e))?;
    let model = models.iter().find(|m| m.id == key && m.state != "removed").ok_or_else(|| bad(C, "no such model"))?;
    let others = used_by(&models, &|m| m.id == key);
    let keep = |h: &Sha256Hex| others.contains(h.as_str());
    let roots: BTreeSet<&String> = model.files.iter().flat_map(|f| f.stores.iter()).collect();
    // every store is known before anything changes
    let mut stores = Vec::new();
    for root in roots {
        let index = s.prefs.model_stores.iter().position(|r| r == root).ok_or_else(|| bad(C, format!("store `{root}` is not one of yours")))?;
        stores.push((root, open_store(s, index, C)?));
    }
    forget(s, &key)?;
    let mut gone = delete_quarantined(s, model, &keep)?;
    for (root, store) in &stores {
        let deleted = if let Some(digest) = package_of(store, model) {
            view::remove_package(store, &digest, &keep).map_err(|e| model_err(C, e))?
        } else {
            let mut deleted = Vec::new();
            for f in &model.files {
                let hash = Sha256Hex::parse(&f.sha256).map_err(|e| model_err(C, e))?;
                if view::remove_file(store, &hash, &keep).map_err(|e| model_err(C, e))? {
                    deleted.push(hash);
                }
            }
            deleted
        };
        let deleted: Vec<String> = deleted.iter().map(|h| h.as_str().to_owned()).collect();
        journal.removed(&key, &deleted, root);
        gone += deleted.len();
    }
    if stores.is_empty() {
        journal.retired(&key);
    }
    Ok(json!({"key": key, "deletedFiles": gone}))
}

/// A quarantined file has no placement: it is looked for in the quarantine of every store.
fn delete_quarantined(s: &mut Session, model: &InstalledModel, keep: &dyn Fn(&Sha256Hex) -> bool) -> Result<usize> {
    const C: &str = "models.remove";
    if model.state != "quarantined" {
        return Ok(0);
    }
    let mut gone = 0;
    for index in 0..s.prefs.model_stores.len() {
        let Ok(store) = open_store(s, index, C) else { continue };
        let dir = store.quarantine_dir();
        if is_link(&dir) {
            continue;
        }
        for f in &model.files {
            let hash = Sha256Hex::parse(&f.sha256).map_err(|e| model_err(C, e))?;
            if !keep(&hash) && std::fs::remove_file(dir.join(hash.as_str())).is_ok() {
                gone += 1;
            }
        }
    }
    Ok(gone)
}

#[cfg(test)]
#[path = "models_remove_tests.rs"]
mod tests;
