//! Model manager commands (MM-UI engine side, plan `docs/ai/CFA4-MODEL-MANAGER-001.md` §3, AC-25, AC-27).
//!
//! | command | what it does |
//! |---|---|
//! | `models.stores` | the model stores the user chose (root, free space) and the XDG path offered only as a suggestion |
//! | `models.chooseStore` | adds a store the user chose (must exist, be writable and have room); creates only the three areas under it |
//! | `models.moveModel` | moves one stored model from one store to another, on the user's explicit command only |
//! | `models.fit` | the llmfit verdict of a language model on the given hardware (no network; unknown model = unknown) |
//!
//! Nothing here downloads. There is no default store: until the user chooses one, import and download
//! are refused (AC-25). The chosen store roots are saved in the user preferences (`modelStores`), so
//! they survive a restart. A root that is not mounted stays in the list as unavailable: it is never
//! dropped and never indexed (plan §3); its slot (index) is kept.

use std::path::Path;

use cfa4_ai_llmfit::{Engine, Hardware, ModelKind};
use cfa4_ai_models::{Sha256Hex, StoreLocation, location, move_model};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, f64_p, str_p, u64_p};
use crate::{EngineError, Result, Session};

fn model_err(cmd: &str, e: impl std::fmt::Display) -> EngineError {
    bad(cmd, e.to_string())
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let rows: Vec<Value> = s
        .prefs
        .model_stores
        .iter()
        .enumerate()
        .map(|(i, root)| {
            let p = Path::new(root);
            let available = p.is_dir();
            json!({"index": i, "root": root, "available": available, "freeBytes": if available { location::free_space(p).ok() } else { None }})
        })
        .collect();
    let suggested = location::suggest_root(std::env::var("XDG_DATA_HOME").ok().as_deref(), std::env::var("HOME").ok().as_deref());
    Ok(json!({"stores": rows, "chosen": !rows.is_empty(), "suggested": suggested.map(|p| p.to_string_lossy().to_string())}))
}

fn choose(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_p(p, "path").ok_or_else(|| bad("models.chooseStore", "`path` is required"))?;
    let loc = StoreLocation::choose(Path::new(path), u64_p(p, "neededBytes").unwrap_or(0)).map_err(|e| model_err("models.chooseStore", e))?;
    let root = loc.root().to_string_lossy().to_string();
    let index = match s.prefs.model_stores.iter().position(|r| *r == root) {
        Some(i) => i,
        None => {
            let mut prefs = s.prefs.clone();
            prefs.model_stores.push(root.clone());
            s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
            s.prefs.model_stores.len().saturating_sub(1)
        }
    };
    Ok(json!({"index": index, "root": root}))
}

fn index_p(p: &Value, key: &str, cmd: &str) -> Result<usize> {
    u64_p(p, key).and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad(cmd, format!("`{key}` (a store index) is required")))
}

/// The store at a saved slot, re-checked now; an unmounted root is refused, not removed.
fn open_store(s: &Session, index: usize, cmd: &str) -> Result<StoreLocation> {
    let root = s.prefs.model_stores.get(index).ok_or_else(|| bad(cmd, "no such store: the user must choose one first"))?;
    StoreLocation::choose(Path::new(root), 0).map_err(|e| model_err(cmd, format!("store `{root}` is unavailable: {e}")))
}

fn move_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.moveModel";
    let hash = Sha256Hex::parse(str_p(p, "hash").unwrap_or("")).map_err(|e| model_err(C, e))?;
    let (from, to) = (index_p(p, "from", C)?, index_p(p, "to", C)?);
    let (a, b) = (open_store(s, from, C)?, open_store(s, to, C)?);
    // No model use is tracked in the engine yet; the caller must not move a model that a job runs.
    let moved = move_model(&a, &b, &hash, &|_| false).map_err(|e| model_err(C, e))?;
    Ok(json!({"hash": hash.as_str(), "result": format!("{moved:?}")}))
}

fn fit(_: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.fit";
    let model = str_p(p, "model").ok_or_else(|| bad(C, "`model` is required"))?;
    let kind = match str_p(p, "kind").unwrap_or("language") {
        "language" => ModelKind::Language,
        "embedding" => ModelKind::Embedding,
        "other" => ModelKind::Other,
        k => return Err(bad(C, format!("unknown kind `{k}` (language, embedding, other)"))),
    };
    let ram = f64_p(p, "ramGb").filter(|v| v.is_finite() && *v > 0.0).ok_or_else(|| bad(C, "`ramGb` must be a positive number"))?;
    let cores =
        u64_p(p, "cpuCores").and_then(|v| usize::try_from(v).ok()).filter(|c| (1..=4096).contains(c)).ok_or_else(|| bad(C, "`cpuCores` must be 1 to 4096"))?;
    let vram = match p.get("vramGb") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_f64().filter(|x| x.is_finite() && *x > 0.0).ok_or_else(|| bad(C, "`vramGb` must be a positive number"))?),
    };
    let (verdict, mismatch) = Engine::new().verdict(model, kind, &Hardware { ram_gb: ram, cpu_cores: cores, vram_gb: vram });
    Ok(json!({"model": model, "verdict": verdict, "differsFromDetection": mismatch}))
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        q("models.stores", "Model Stores", "{}", list),
        q("models.chooseStore", "Choose Model Store", r#"{"path":string,"neededBytes":int?}"#, choose),
        q("models.moveModel", "Move Model Between Stores", r#"{"hash":sha256,"from":int,"to":int}"#, move_cmd),
        q(
            "models.fit",
            "Language Model Fit (llmfit)",
            r#"{"model":string,"kind":"language"|"embedding"|"other"="language","ramGb":f,"cpuCores":int,"vramGb":f?}"#,
            fit,
        ),
    ]
}
