//! Model manager commands (MM-UI engine side, plan `docs/ai/CFA4-MODEL-MANAGER-001.md` §3, AC-25, AC-27).
//!
//! | command | what it does |
//! |---|---|
//! | `models.stores` | the model stores the user chose (root, free space) and the XDG path offered only as a suggestion |
//! | `models.chooseStore` | adds a store the user chose (must exist, be writable and have room); creates only the three areas under it |
//! | `models.moveModel` | moves one stored model from one store to another, on the user's explicit command only |
//! | `models.download` | downloads one model on the user's explicit command: plan (terms accepted, source alive, files not yet stored), `cfa4-fetch`, then the normal import steps (hash, format, modelscan, quarantine) |
//! | `models.fit` | the llmfit verdict of a language model on the given hardware (no network; unknown model = unknown) |
//!
//! Nothing here downloads. There is no default store: until the user chooses one, import and download
//! are refused (AC-25). The chosen store roots are saved in the user preferences (`modelStores`), so
//! they survive a restart. A root that is not mounted stays in the list as unavailable: it is never
//! dropped and never indexed (plan §3); its slot (index) is kept.

use std::path::Path;

use cfa4_ai_llmfit::{Engine, Hardware, ModelKind};
use cfa4_ai_models::{
    DownloadPlan, ImportOutcome, ModelRecord, ModelscanRunner, Scanner, Scope, Sha256Hex, StoreLocation, finish_download, location, move_model, plan_download,
};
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

/// The modelscan program the user installed (`CFA4_MODELSCAN`, an absolute path), if any. Without
/// it a pickle or HDF5 file is refused after the download; the other formats still import.
fn scanner() -> Option<ModelscanRunner> {
    let path = std::path::PathBuf::from(std::env::var_os("CFA4_MODELSCAN")?);
    path.is_absolute().then(|| ModelscanRunner::new(path, std::time::Duration::from_secs(300)))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Downloads one model into a store the user chose, on the user's explicit command only. With
/// `acceptTerms: true` the user's acceptance of unclear weights or dataset terms is saved first
/// (one time per model and weights hash); without it, a model whose terms are unclear is refused.
fn download(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.download";
    let rec: ModelRecord = serde_json::from_value(p.get("record").cloned().ok_or_else(|| bad(C, "`record` is required"))?).map_err(|e| model_err(C, e))?;
    let store = open_store(s, index_p(p, "store", C)?, C)?;
    let project = str_p(p, "project");
    if p.get("acceptTerms").and_then(Value::as_bool) == Some(true) && s.prefs.model_acceptances.needs_acceptance(&rec, project) {
        let mut prefs = s.prefs.clone();
        let scope = project.map_or(Scope::Everywhere, |r| Scope::Project(r.to_owned()));
        let warning = rec.license.warnings().iter().map(|w| format!("{w:?}")).collect::<Vec<_>>().join(", ");
        prefs.model_acceptances.accept(&rec, scope, unix_now(), &format!("unclear terms accepted by the user: {warning}"));
        s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    }
    let plan = plan_download(&rec, &store, &s.prefs.model_acceptances, project).map_err(|e| model_err(C, e))?;
    if plan.files.is_empty() {
        return Ok(json!({"model": rec.id.as_str(), "downloaded": 0, "results": []}));
    }
    let files: Vec<(String, String, String, u64)> = plan.files.iter().map(|f| (f.name.clone(), f.url.clone(), f.sha256.as_str().to_owned(), f.size)).collect();
    if p.get("wait").and_then(Value::as_bool) == Some(true) || cfg!(target_arch = "wasm32") {
        return fetch_and_finish(&store, &rec, &plan, files, None).map_err(|e| bad(C, e));
    }
    // E4 (plan 6f): the download is a background job in the task queue, so the engine is not blocked
    // while it runs; `jobs.list` shows it and `jobs.cancel` stops it. The files are still checked
    // against the recorded SHA-256 and scanned before they are installed.
    let id = s.jobs.iter().map(|j| j.id).max().unwrap_or(0) + 1;
    let job = crate::Job { id, label: format!("Download model {}", rec.id.as_str()), progress: Default::default(), result: Default::default() };
    let (progress, result) = (job.progress.clone(), job.result.clone());
    let model = rec.id.as_str().to_owned();
    let count = plan.files.len();
    let (prog, res) = (progress.clone(), result.clone());
    let run = crate::export_tools::guard_job(progress, result, move || {
        use std::sync::atomic::Ordering;
        let t0 = web_time::Instant::now();
        let outcome = fetch_and_finish(&store, &rec, &plan, files, Some(&prog));
        let report = |status: String| {
            *prog.status.lock().unwrap_or_else(|x| x.into_inner()) = status;
            cfa4_export::Report {
                path: String::new(),
                frames: 0,
                seconds: t0.elapsed().as_secs_f64(),
                bytes: prog.done.load(Ordering::Relaxed),
                render_fps: 0.0,
                extra_files: Vec::new(),
            }
        };
        let r = match outcome {
            Ok(v) => Ok(report(v.to_string())),
            Err(e) => {
                *prog.status.lock().unwrap_or_else(|x| x.into_inner()) = e.clone();
                *prog.error.lock().unwrap_or_else(|x| x.into_inner()) = Some(e.clone());
                Err(e)
            }
        };
        prog.finished.store(true, Ordering::Relaxed);
        *res.lock().unwrap_or_else(|x| x.into_inner()) = Some(r);
    });
    s.jobs.push(job);
    crate::background::start(s, id, crate::background::Need::background(512, 1), "cfa4-model-download", run)?;
    Ok(json!({"model": model, "job": id, "files": count, "poll": "jobs.list", "cancel": "jobs.cancel"}))
}

/// Fetch the planned files through the confined downloader, then verify, scan and install them.
/// The result lists one status per file. `progress` (a background job) gets the byte count and can
/// cancel; without it the call blocks and cannot be cancelled.
fn fetch_and_finish(
    store: &StoreLocation,
    rec: &ModelRecord,
    plan: &DownloadPlan,
    files: Vec<(String, String, String, u64)>,
    progress: Option<&cfa4_export::Progress>,
) -> std::result::Result<Value, String> {
    use std::sync::atomic::Ordering;
    if let Some(p) = progress {
        p.total.store(files.iter().map(|f| f.3).fold(0_u64, u64::saturating_add), Ordering::Relaxed);
    }
    crate::security::download(&plan.dir, files, &mut |done, _total, file| {
        if let Some(p) = progress {
            p.done.store(done, Ordering::Relaxed);
            *p.status.lock().unwrap_or_else(|e| e.into_inner()) = file.to_owned();
            return !p.cancel.load(Ordering::Relaxed);
        }
        true
    })?;
    let runner = scanner();
    let outcomes = finish_download(store, rec, plan, runner.as_ref().map(|r| r as &dyn Scanner), &[]).map_err(|e| e.to_string())?;
    let results: Vec<Value> = outcomes
        .iter()
        .zip(&plan.files)
        .map(|(o, f)| {
            let (status, detail) = match o {
                ImportOutcome::Installed { .. } => ("installed", String::new()),
                ImportOutcome::AlreadyPresent { .. } => ("alreadyPresent", String::new()),
                ImportOutcome::Quarantined { findings, .. } => ("quarantined", format!("{} finding(s)", findings.len())),
                ImportOutcome::Refused { reason, .. } => ("refused", format!("{reason:?}")),
            };
            json!({"sha256": f.sha256.as_str(), "status": status, "detail": detail})
        })
        .collect();
    Ok(json!({"model": rec.id.as_str(), "downloaded": plan.files.len(), "results": results}))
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
        q("models.download", "Download Model", r#"{"record":ModelRecord,"store":int,"project":string?,"acceptTerms":bool?,"wait":bool=false}"#, download),
        q(
            "models.fit",
            "Language Model Fit (llmfit)",
            r#"{"model":string,"kind":"language"|"embedding"|"other"="language","ramGb":f,"cpuCores":int,"vramGb":f?}"#,
            fit,
        ),
    ]
}
