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
//! are refused (AC-25). The chosen stores live in memory for the session; saving them next to the
//! `ai.model*` tables is a later step.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use cfa4_ai_llmfit::{Engine, Hardware, ModelKind};
use cfa4_ai_models::{Sha256Hex, StoreLocation, Stores, location, move_model};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, f64_p, str_p, u64_p};
use crate::{EngineError, Result, Session};

fn stores() -> MutexGuard<'static, Stores> {
    static S: OnceLock<Mutex<Stores>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Stores::new())).lock().unwrap_or_else(PoisonError::into_inner)
}

fn model_err(cmd: &str, e: impl std::fmt::Display) -> EngineError {
    bad(cmd, e.to_string())
}

fn list(_: &mut Session, _: &Value) -> Result<Value> {
    let s = stores();
    let rows: Vec<Value> = s
        .all()
        .iter()
        .enumerate()
        .map(|(i, l)| json!({"index": i, "root": l.root().to_string_lossy(), "freeBytes": location::free_space(l.root()).ok()}))
        .collect();
    let suggested = location::suggest_root(std::env::var("XDG_DATA_HOME").ok().as_deref(), std::env::var("HOME").ok().as_deref());
    Ok(json!({"stores": rows, "chosen": !rows.is_empty(), "suggested": suggested.map(|p| p.to_string_lossy().to_string())}))
}

fn choose(_: &mut Session, p: &Value) -> Result<Value> {
    let path = str_p(p, "path").ok_or_else(|| bad("models.chooseStore", "`path` is required"))?;
    let loc = StoreLocation::choose(Path::new(path), u64_p(p, "neededBytes").unwrap_or(0)).map_err(|e| model_err("models.chooseStore", e))?;
    let mut s = stores();
    s.add(loc.clone());
    let index = s.all().iter().position(|l| *l == loc).unwrap_or(0);
    Ok(json!({"index": index, "root": loc.root().to_string_lossy()}))
}

fn index_p(p: &Value, key: &str, cmd: &str) -> Result<usize> {
    u64_p(p, key).and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad(cmd, format!("`{key}` (a store index) is required")))
}

fn move_cmd(_: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.moveModel";
    let hash = Sha256Hex::parse(str_p(p, "hash").unwrap_or("")).map_err(|e| model_err(C, e))?;
    let (from, to) = (index_p(p, "from", C)?, index_p(p, "to", C)?);
    let s = stores();
    let (a, b) = (s.require(from).map_err(|e| model_err(C, e))?, s.require(to).map_err(|e| model_err(C, e))?);
    // No model use is tracked in the engine yet; the caller must not move a model that a job runs.
    let moved = move_model(a, b, &hash, &|_| false).map_err(|e| model_err(C, e))?;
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
