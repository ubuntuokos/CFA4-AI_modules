//! The stem separation packages (audio master plan 18.6, S3): what they are, and their install from
//! the user's own conversions (`models.convert` per file, then `models.stems.install`).
//!
//! Nothing is downloaded here. Installing is the user's decision (`human_only`, R5.12), like the
//! licence acceptance (`models.license.accept`) and the run approval (`models.run.approve`), which
//! take the `record` of `models.stems.list`.

use cfa4_ai_models::ModelRecord;
use cfa4_audio_pipeline::{StemModel, install_stem_package, load_stem_package};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::models::{index_p, open_store};
use crate::{EngineError, Result, Session};

const MODELS: [StemModel; 3] = [StemModel::V1Large, StemModel::V1Small, StemModel::DereverbV1Large];

fn record(model: StemModel) -> Result<ModelRecord> {
    model.record().map_err(|e| EngineError::Other(format!("the stem model record: {e}")))
}

/// The records, for the licence and run-approval commands.
pub(crate) fn records() -> Result<Vec<ModelRecord>> {
    MODELS.into_iter().map(record).collect()
}

fn model(p: &Value, cmd: &str) -> Result<StemModel> {
    let id = str_p(p, "model").ok_or_else(|| bad(cmd, "`model` is required"))?;
    MODELS.into_iter().find(|m| m.id() == id).ok_or_else(|| bad(cmd, "unknown stem model"))
}

/// The three packages; `installed` only when a store is named.
fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.stems.list";
    let store = match p.get("store") {
        Some(_) => Some(open_store(s, index_p(p, "store", C)?, C)?),
        None => None,
    };
    let mut entries = Vec::new();
    for m in MODELS {
        let rec = record(m)?;
        let installed = store.as_ref().map(|st| load_stem_package(st.root(), m).is_ok());
        let files: Vec<Value> = m.source_files().iter().map(|f| json!({"name": f.name, "size": f.size, "sha256": f.sha256, "url": f.url()})).collect();
        entries.push(json!({
            "id": m.id(),
            "module": m.module(),
            "files": files,
            "installed": installed,
            "accepted": s.prefs.model_acceptances.is_accepted(&rec, None),
            "approved": s.prefs.model_run_approvals.is_approved(&rec, m.module()),
            "record": rec,
        }));
    }
    Ok(json!({"entries": entries}))
}

/// Installs a package from finished conversions of exactly its files (`human_only`).
fn install(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.stems.install";
    let m = model(p, C)?;
    let store = open_store(s, index_p(p, "store", C)?, C)?;
    let ids = p.get("conversions").and_then(Value::as_array).ok_or_else(|| bad(C, "`conversions` (a list of conversion ids) is required"))?;
    if ids.len() != m.source_files().len() {
        return Err(bad(C, "give one conversion for every file of the package"));
    }
    let mut dirs = Vec::with_capacity(ids.len());
    let mut done = Vec::with_capacity(ids.len());
    for id in ids {
        let dir = crate::models_convert::folder(&store, id.as_str().unwrap_or(""), C)?;
        let mut converted = crate::models_convert::read_record(&dir, C)?;
        // only the file in this conversion's own folder, whatever the saved record names
        converted.output = dir.join("model.safetensors");
        done.push(converted);
        dirs.push(dir);
    }
    install_stem_package(store.root(), m, &done).map_err(|e| bad(C, e.to_string()))?;
    for dir in dirs {
        let _ = std::fs::remove_dir_all(dir);
    }
    Ok(json!({"model": m.id(), "installed": true}))
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        q("models.stems.list", "Stem Separation Models", r#"{"store":int?}"#, list),
        q("models.stems.install", "Install Stem Separation Model (human only)", r#"{"model":string,"store":int,"conversions":[string]}"#, install),
    ]
}
