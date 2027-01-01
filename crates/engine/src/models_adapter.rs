//! LoRA adapters and lineage (CFA4-MODEL-MANAGER-001 15.3/G, ST-7). The user says which installed
//! model is the base of an adapter (`models.adapter.attach`, `human_only`); CFA4 checks from the
//! headers that the adapter fits it. A runner asks `models.adapter.view` before it applies one: the
//! base must still be the recorded package. Nothing here merges or activates a model.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;

use cfa4_ai_models::adapter::{self, CONFIG_FILE, LoraConfig, MAX_CONFIG_BYTES, WEIGHTS_FILE};
use cfa4_ai_models::safetensors::{self, Limits, TensorShapes};
use cfa4_ai_models::{Sha256Hex, StoreLocation, sha256_file, view};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::models::{InstalledFile, InstalledModel, ModelJournal, ModelLink, index_p, model_err, open_store};
use crate::{Result, Session};

const RELATION: &str = "adapter_of";

fn journal(s: &Session, cmd: &str) -> Result<std::sync::Arc<dyn ModelJournal>> {
    s.model_journal.clone().ok_or_else(|| bad(cmd, "the list of installed models needs the database"))
}

/// A recorded model a module may use.
fn usable<'a>(models: &'a [InstalledModel], p: &Value, name: &str, cmd: &str) -> Result<&'a InstalledModel> {
    let key = str_p(p, name).ok_or_else(|| bad(cmd, format!("`{name}` is required")))?;
    let model = models.iter().find(|m| m.id == key && m.state != "removed").ok_or_else(|| bad(cmd, format!("no such model: `{name}`")))?;
    if !matches!(model.state.as_str(), "installed" | "update_available" | "retired") {
        return Err(bad(cmd, format!("`{key}` is {}: it cannot be used", model.state)));
    }
    Ok(model)
}

/// A store of the user that holds every file of the model.
fn store_of(s: &Session, model: &InstalledModel, cmd: &str) -> Result<(usize, StoreLocation)> {
    let index = s
        .prefs
        .model_stores
        .iter()
        .position(|root| !model.files.is_empty() && model.files.iter().all(|f| f.stores.contains(root)))
        .ok_or_else(|| bad(cmd, format!("the files of `{}` are not together in one of your stores", model.id)))?;
    Ok((index, open_store(s, index, cmd)?))
}

/// The package id: the manifest digest of a model folder, or the single file's hash.
fn package_id(store: &StoreLocation, model: &InstalledModel, cmd: &str) -> Result<Sha256Hex> {
    if let Some(digest) = crate::models_package::package_of(store, model) {
        return Ok(digest);
    }
    match model.files.as_slice() {
        [one] => Sha256Hex::parse(&one.sha256).map_err(|e| model_err(cmd, e)),
        _ => Err(bad(cmd, format!("`{}` has no package description in the store", model.id))),
    }
}

fn file<'a>(model: &'a InstalledModel, name: &str) -> Option<&'a InstalledFile> {
    model.files.iter().find(|f| f.file_name == name)
}

/// The tensors of one safetensors file of a store.
fn shapes(store: &StoreLocation, f: &InstalledFile, cmd: &str) -> Result<TensorShapes> {
    let hash = Sha256Hex::parse(&f.sha256).map_err(|e| model_err(cmd, e))?;
    let io = |e: std::io::Error| bad(cmd, format!("`{}`: {e}", f.file_name));
    let file = fs::File::open(store.store_path(&hash)).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    let (_, tensors) = safetensors::inspect_shapes(file, len, Limits::default()).map_err(|e| model_err(cmd, e))?;
    if tensors.is_empty() {
        return Err(bad(cmd, format!("`{}` has no readable safetensors header", f.file_name)));
    }
    Ok(tensors)
}

fn config(store: &StoreLocation, model: &InstalledModel, cmd: &str) -> Result<LoraConfig> {
    let f = file(model, CONFIG_FILE).ok_or_else(|| bad(cmd, format!("unknown adapter format: `{}` has no {CONFIG_FILE}", model.id)))?;
    let hash = Sha256Hex::parse(&f.sha256).map_err(|e| model_err(cmd, e))?;
    let io = |e: std::io::Error| bad(cmd, format!("{CONFIG_FILE}: {e}"));
    let mut bytes = Vec::new();
    fs::File::open(store.store_path(&hash)).map_err(io)?.take(MAX_CONFIG_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(io)?;
    adapter::parse_config(&bytes).map_err(|e| bad(cmd, e))
}

/// Both sides checked: the number of adapted layers and what the configuration claims.
fn fit(adapter_store: &StoreLocation, child: &InstalledModel, base_store: &StoreLocation, base: &InstalledModel, cmd: &str) -> Result<(usize, LoraConfig)> {
    let config = config(adapter_store, child, cmd)?;
    let weights = file(child, WEIGHTS_FILE).ok_or_else(|| bad(cmd, format!("unknown adapter format: `{}` has no {WEIGHTS_FILE}", child.id)))?;
    if file(base, CONFIG_FILE).is_some() {
        return Err(bad(cmd, "the base model is an adapter itself"));
    }
    let lora = shapes(adapter_store, weights, cmd)?;
    let mut tensors = BTreeMap::new();
    for f in base.files.iter().filter(|f| f.file_name.ends_with(".safetensors")) {
        tensors.extend(shapes(base_store, f, cmd)?);
    }
    if tensors.is_empty() {
        return Err(bad(cmd, "the base model has no safetensors weights"));
    }
    let layers = adapter::check(&lora, &tensors, &config).map_err(|e| bad(cmd, e))?;
    Ok((layers, config))
}

/// `models.adapter.attach` (`human_only`): the user says which model the adapter belongs to.
fn attach(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.adapter.attach";
    let journal = journal(s, C)?;
    let models = journal.list().map_err(|e| bad(C, e))?;
    let (child, base) = (usable(&models, p, "key", C)?, usable(&models, p, "base", C)?);
    if child.id == base.id {
        return Err(bad(C, "a model cannot be its own base"));
    }
    let ((_, a), (_, b)) = (store_of(s, child, C)?, store_of(s, base, C)?);
    let (layers, config) = fit(&a, child, &b, base, C)?;
    let package = package_id(&b, base, C)?;
    let known = journal.lineage(&child.id).map_err(|e| bad(C, e))?;
    // what a training run wrote down is a fact; a header match cannot replace it
    if known.iter().any(|l| l.relation == RELATION && l.params["basis"] != "structure" && l.parent_package.as_deref() != Some(package.as_str())) {
        return Err(bad(C, "this adapter was made for another base model"));
    }
    if !known.iter().any(|l| l.relation == RELATION && l.parent_key == base.id && l.params["basis"] != "structure") {
        let link = ModelLink {
            parent_key: base.id.clone(),
            parent_package: Some(package.as_str().to_owned()),
            relation: RELATION.to_owned(),
            tool: "cfa4 adapter check".to_owned(),
            tool_version: env!("CARGO_PKG_VERSION").to_owned(),
            params: json!({"basis": "structure", "layers": layers, "claimedBase": config.base_model_name}),
        };
        journal.attach(&child.id, &link).map_err(|e| bad(C, e))?;
    }
    Ok(json!({"key": child.id, "base": base.id, "basePackage": package.as_str(), "layers": layers}))
}

/// The verified folder (or single file) of a model, for a runner.
fn verified_path(store: &StoreLocation, model: &InstalledModel, package: &Sha256Hex, cmd: &str) -> Result<String> {
    let path = if view::read_package(store, package).is_ok() {
        view::open_for_runner(store, package).map_err(|e| model_err(cmd, e))?
    } else {
        let path = store.store_path(package);
        if sha256_file(&path).map_err(|e| model_err(cmd, e))?.0 != *package {
            return Err(bad(cmd, format!("a file of `{}` changed", model.id)));
        }
        path
    };
    Ok(path.to_string_lossy().into_owned())
}

/// `models.adapter.view`: what a runner loads. Refused unless the adapter is recorded for this
/// base, the base is still the same package, and the sizes still fit.
fn open_view(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.adapter.view";
    let journal = journal(s, C)?;
    let models = journal.list().map_err(|e| bad(C, e))?;
    let (child, base) = (usable(&models, p, "key", C)?, usable(&models, p, "base", C)?);
    let store = open_store(s, index_p(p, "store", C)?, C)?;
    let (package, base_package) = (package_id(&store, child, C)?, package_id(&store, base, C)?);
    let links = journal.lineage(&child.id).map_err(|e| bad(C, e))?;
    let link =
        links.iter().find(|l| l.relation == RELATION && l.parent_key == base.id).ok_or_else(|| bad(C, "the adapter is not recorded for this base model"))?;
    if link.parent_package.as_deref() != Some(base_package.as_str()) {
        return Err(bad(C, "the base model changed since the adapter was recorded for it"));
    }
    fit(&store, child, &store, base, C)?;
    Ok(json!({
        "adapter": verified_path(&store, child, &package, C)?,
        "base": verified_path(&store, base, &base_package, C)?,
        "match": link.params["basis"].as_str().unwrap_or("recorded"),
    }))
}

/// `models.lineage`: what a model was made from and the adapters recorded for it.
fn lineage(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.lineage";
    let key = str_p(p, "key").ok_or_else(|| bad(C, "`key` is required"))?;
    let journal = journal(s, C)?;
    let made_from = journal.lineage(key).map_err(|e| bad(C, e))?;
    let adapters = journal.adapters_of(key).map_err(|e| bad(C, e))?;
    Ok(json!({"key": key, "madeFrom": made_from, "adapters": adapters}))
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        q("models.lineage", "Model Lineage and Adapters", r#"{"key":string}"#, lineage),
        q("models.adapter.attach", "Attach Adapter to Base Model (human only)", r#"{"key":string,"base":string}"#, attach),
        q("models.adapter.view", "Open Adapter and Base for a Runner", r#"{"key":string,"base":string,"store":int}"#, open_view),
    ]
}

#[cfg(test)]
#[path = "models_adapter_tests.rs"]
mod tests;
