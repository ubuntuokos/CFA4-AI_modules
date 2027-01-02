//! Model manager commands (MM-UI engine side, plan `docs/ai/CFA4-MODEL-MANAGER-001.md` §3, AC-25, AC-27).
//!
//! | command | what it does |
//! |---|---|
//! | `models.stores` | the model stores the user chose (root, free space) and the XDG path offered only as a suggestion |
//! | `models.installed` | the models PostgreSQL records, with their files and the stores that hold them |
//! | `models.chooseStore` | adds a store the user chose (must exist, be writable and have room); creates only the three areas under it |
//! | `models.moveModel` | moves one stored model from one store to another, on the user's explicit command only |
//! | `models.download` | downloads one model on the user's explicit command: plan (terms accepted, source alive, files not yet stored), `cfa4-fetch`, then the normal import steps (hash, format, modelscan, quarantine) |
//! | `models.import` | puts one model file the user already has into a chosen store, with the same import steps (module `models_import`) |
//! | `models.fit` | the llmfit verdict of a language model on the given hardware (no network; unknown model = unknown) |
//!
//! Nothing here downloads. There is no default store: until the user chooses one, import and download
//! are refused (AC-25). The chosen store roots are saved in the user preferences (`modelStores`), so
//! they survive a restart; with PostgreSQL the stores, the acceptances and the imported models are also
//! kept in the `ai` schema (plan §12.3, [`ModelJournal`]).
//!
//! A root that is not mounted stays in the list as unavailable: it is never
//! dropped and never indexed (plan §3); its slot (index) is kept.

use std::path::Path;
use std::sync::Arc;

use cfa4_ai_llmfit::{Engine, Hardware, Measured, ModelKind};
use cfa4_ai_models::{
    Acceptance, DownloadPlan, ImportOutcome, ModelRecord, ModelState, ModelscanRunner, Scanner, Scope, Sha256Hex, StoreLocation, finish_download, location,
    move_model, plan_download,
};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, f64_p, str_p, u64_p};
use crate::{EngineError, Result, Session};

/// One saved acceptance of a model's terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedAcceptance {
    pub model: String,
    pub weight_sha256: String,
    pub scope: Scope,
    pub acceptance: Acceptance,
}

/// What the database already knows when the session starts.
#[derive(Clone, Debug, Default)]
pub struct SavedModels {
    /// Store roots, oldest first.
    pub stores: Vec<String>,
    pub acceptances: Vec<SavedAcceptance>,
    pub behaviours: Vec<crate::models_behaviour::SavedBehaviour>,
}

/// One file of a recorded model, with the store roots that hold it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledFile {
    pub sha256: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub stores: Vec<String>,
}

/// One recorded model, as the database knows it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledModel {
    pub id: String,
    pub family: String,
    pub revision: String,
    /// The model state's snake_case name (`installed`, `quarantined`, ...).
    pub state: String,
    pub files: Vec<InstalledFile>,
}

/// One row of what a model was made from (`ai.model_lineage`). The parent may be gone by now.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelLink {
    pub parent_key: String,
    /// The parent's package id (the manifest digest, or the single file's hash).
    pub parent_package: Option<String>,
    /// `adapter_of`, `converted_from`, `merged_from` or `quantized_from`.
    pub relation: String,
    pub tool: String,
    pub tool_version: String,
    pub params: Value,
}

/// One state change of a model (`ai.model_event`, append-only).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEventRow {
    pub from_state: Option<String>,
    pub to_state: String,
    pub reason: String,
    /// Unix seconds.
    pub at: i64,
}

/// One check of a model's file (`ai.verification`): what was stated, what CFA4 measured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelCheck {
    pub sha256: String,
    /// `hash`, `format` or `license`.
    pub kind: &'static str,
    /// `pass`, `fail` or `unknown`.
    pub result: &'static str,
    pub claimed: Option<String>,
    pub measured: Option<String>,
    pub detail: String,
    /// The inspector's verdict on the file (`ai.verification.verdict`, CFA4-MODEL-MANAGER-001 14.1):
    /// `clean`, `suspicious`, `incomplete`, `malicious` or `error`. Only on a `format` row of an
    /// inspected format.
    pub verdict: Option<String>,
}

/// What the checks of a model folder learned about one of its files.
#[derive(Clone, Debug, PartialEq)]
pub struct FileDetail {
    pub file_name: String,
    /// The position of a shard of a sharded model.
    pub shard_no: Option<u32>,
    /// The summary of a weights file's inspection.
    pub inspection: Option<Value>,
}

/// What the database keeps about one model beyond the list, for its data sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelDetails {
    pub source_url: String,
    pub files: Vec<FileDetail>,
}

/// The persistent copy of the model manager's state (plan §12.3). The application wires in
/// PostgreSQL (`cfa4-ai-store`, L5). The preferences stay the fallback: a failed write is reported
/// by the implementation and never fails the user's command.
pub trait ModelJournal: Send + Sync {
    /// The user added a store.
    fn store_chosen(&self, root: &str);
    /// The user accepted a model's terms.
    fn accepted(&self, acceptance: &SavedAcceptance);
    /// The user took an acceptance back (model id, weights hash, scope). Without this the database
    /// copy would bring the acceptance back at the next start.
    fn revoked(&self, _model: &str, _weight_sha256: &str, _scope: &Scope) {}
    /// The user said how a recorded model behaves.
    fn labelled(&self, _model: &str, _revision: &str, _label: &cfa4_ai_models::BehaviourLabel) {}
    /// A model's files were checked and are installed (or quarantined) in the store at `root`.
    fn imported(&self, record: &ModelRecord, root: &str);
    /// [`Self::imported`] for a model folder, with what was read about its files. Default: only
    /// the model and its files are kept.
    fn imported_package(&self, record: &ModelRecord, root: &str, _details: &[FileDetail]) {
        self.imported(record, root);
    }
    /// What the checks of the model `key` found. Default: nothing keeps it.
    fn verified(&self, _key: &str, _checks: &[ModelCheck]) {}
    /// One file moved between two stores.
    fn moved(&self, sha256: &str, from_root: &str, to_root: &str);
    /// A file is now in the store at `root` as well.
    fn copied(&self, _sha256: &str, _root: &str) {}
    /// The model `key` was made from the file `source_sha256` by the converter.
    fn converted(&self, _key: &str, _source_sha256: &str, _tool_version: &str) {}
    /// The user chose the base model of the adapter `key`.
    fn attach(&self, _key: &str, _link: &ModelLink) -> std::result::Result<(), String> {
        Err("this model journal cannot record what a model was made from".to_owned())
    }
    /// What the model `key` was made from, oldest first.
    fn lineage(&self, _key: &str) -> std::result::Result<Vec<ModelLink>, String> {
        Err("this model journal cannot read what a model was made from".to_owned())
    }
    /// The keys of the adapters recorded for the base model `key`.
    fn adapters_of(&self, _key: &str) -> std::result::Result<Vec<String>, String> {
        Err("this model journal cannot list adapters".to_owned())
    }
    /// The user allowed `module` to run this model (16.2/6). Default: nothing keeps it.
    fn used(&self, _record: &ModelRecord, _module: &str) {}
    /// The model `key` was deleted from the store at `root`, together with these files.
    fn removed(&self, _key: &str, _deleted: &[String], _root: &str) {}
    /// The model `key` was deleted and had no file in a store (a built-in model, or a record
    /// without files): it is no longer installed.
    fn retired(&self, _key: &str) {}
    /// The source and the stored file inspections of the model `key`. Default: the database cannot
    /// answer.
    fn details(&self, _key: &str) -> std::result::Result<ModelDetails, String> {
        Err("this model journal cannot read the details of a model".to_owned())
    }
    /// The models the database records (not the removed ones).
    fn list(&self) -> std::result::Result<Vec<InstalledModel>, String>;
    /// The models the database links to `capability` (`ai.model_use`), every revision one entry
    /// (not the removed ones). Default: the database cannot answer.
    fn for_capability(&self, _capability: &str) -> std::result::Result<Vec<InstalledModel>, String> {
        Err("this model journal cannot list models by capability".to_owned())
    }
    /// The state history of one stored model key (`<id>@<revision>`), oldest first. Default: the
    /// database cannot answer.
    fn events(&self, _key: &str) -> std::result::Result<Vec<ModelEventRow>, String> {
        Err("this model journal cannot list model events".to_owned())
    }
}

/// Attaches the database: what it knows is added to the preferences (nothing is removed, the
/// user's store order stays), and what only the preferences know is written to it.
pub fn attach_journal(s: &mut Session, journal: Arc<dyn ModelJournal>, saved: SavedModels) -> Result<()> {
    let mut prefs = s.prefs.clone();
    for root in &prefs.model_stores {
        if !saved.stores.contains(root) {
            journal.store_chosen(root);
        }
    }
    for (model, hash, scope, acceptance) in prefs.model_acceptances.iter() {
        if !saved.acceptances.iter().any(|a| a.model == model && a.weight_sha256 == hash && &a.scope == scope) {
            journal.accepted(&SavedAcceptance {
                model: model.to_owned(),
                weight_sha256: hash.to_owned(),
                scope: scope.clone(),
                acceptance: acceptance.clone(),
            });
        }
    }
    let mut changed = false;
    for known in saved.behaviours {
        let before = prefs.model_behaviours.clone();
        crate::models_behaviour::keep(&mut prefs.model_behaviours, known);
        changed |= before != prefs.model_behaviours;
    }
    for root in saved.stores {
        if !prefs.model_stores.contains(&root) {
            prefs.model_stores.push(root);
            changed = true;
        }
    }
    for a in saved.acceptances {
        changed |= prefs.model_acceptances.restore(&a.model, &a.weight_sha256, a.scope, a.acceptance);
    }
    if s.models_root.is_some() {
        for root in s.model_stores() {
            journal.store_chosen(&root);
        }
    }
    s.model_journal = Some(journal);
    if changed {
        s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    }
    Ok(())
}

/// Records the user's acceptance in the preferences and in the database. `false`: a record without
/// files cannot be accepted.
pub(crate) fn accept_terms(s: &mut Session, rec: &ModelRecord, scope: Scope, warning: &str) -> Result<bool> {
    let mut prefs = s.prefs.clone();
    if !prefs.model_acceptances.accept(rec, scope.clone(), unix_now(), warning) {
        return Ok(false);
    }
    let saved = prefs
        .model_acceptances
        .iter()
        .find(|(m, h, sc, _)| {
            *m == rec.id.as_str() && Some(*h) == cfa4_ai_models::acceptance::weight_hash(rec).as_ref().map(Sha256Hex::as_str) && **sc == scope
        })
        .map(|(m, h, sc, a)| SavedAcceptance { model: m.to_owned(), weight_sha256: h.to_owned(), scope: sc.clone(), acceptance: a.clone() });
    s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
    if let (Some(j), Some(a)) = (&s.model_journal, saved) {
        j.accepted(&a);
    }
    Ok(true)
}

/// Tells the database what an import left in a store. Nothing is recorded for a refused file.
fn journal_import(journal: Option<&Arc<dyn ModelJournal>>, rec: &ModelRecord, outcomes: &[ImportOutcome], root: &str) {
    let Some(j) = journal else { return };
    if outcomes.is_empty() || outcomes.iter().any(|o| matches!(o, ImportOutcome::Refused { .. })) {
        return;
    }
    let mut rec = rec.clone();
    rec.state = if outcomes.iter().any(|o| matches!(o, ImportOutcome::Quarantined { .. })) { ModelState::Quarantined } else { ModelState::Installed };
    j.imported(&rec, root);
}

pub(crate) fn model_err(cmd: &str, e: impl std::fmt::Display) -> EngineError {
    bad(cmd, e.to_string())
}

/// Whether a store can hold a model of several files (15.3/E.6); `None` when it cannot be tried.
fn hardlinks(root: &Path) -> Option<bool> {
    StoreLocation::choose(root, 0).ok().map(|store| cfa4_ai_models::view::can_link(&store))
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let rows: Vec<Value> = s
        .model_stores()
        .iter()
        .enumerate()
        .map(|(i, root)| {
            let p = Path::new(root);
            let available = p.is_dir();
            json!({"index": i, "root": root, "available": available, "freeBytes": if available { location::free_space(p).ok() } else { None },
                   "hardlinks": if available { hardlinks(p) } else { None }})
        })
        .collect();
    let suggested = location::suggest_dev_root(
        std::env::var("CFA4_MODELS_DIR").ok().as_deref(),
        Path::new(location::DEV_MODELS_ROOT).is_dir(),
        std::env::var("XDG_DATA_HOME").ok().as_deref(),
        std::env::var("HOME").ok().as_deref(),
    );
    Ok(json!({"stores": rows, "chosen": !rows.is_empty(), "suggested": suggested.map(|p| p.to_string_lossy().to_string())}))
}

/// The recorded models (plan §12.3). Only the database keeps the records, so without it the list is
/// empty and says so; nothing is guessed from the hash-named files of a store.
fn installed(s: &mut Session, p: &Value) -> Result<Value> {
    let Some(j) = &s.model_journal else {
        return Ok(json!({"database": false, "models": []}));
    };
    let models = j.list().map_err(|e| bad("models.installed", e))?;
    // `key`: only that model, with its data sheet (CFA4-MODEL-MANAGER-001 15.3/J).
    let key = str_p(p, "key");
    let mut rows = Vec::new();
    for m in models.iter().filter(|m| key.is_none_or(|k| m.id == k)) {
        let mut row = json!(m);
        if let Some(row) = row.as_object_mut() {
            crate::models_behaviour::annotate(s, row, &m.id, &m.revision);
            if key.is_some() {
                let details = j.details(&m.id).map_err(|e| bad("models.installed", e))?;
                row.insert("details".to_owned(), crate::models_card::card(s, m, &details));
            }
        }
        rows.push(row);
    }
    Ok(json!({"database": true, "models": rows}))
}

/// The state history of one recorded model (plan 1.8, E2d): what changed, when and why. Only the
/// database keeps it (`ai.model_event`), so without it the list is empty and says so.
fn history(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.history";
    let key = str_p(p, "key")
        .filter(|k| !k.is_empty() && k.chars().count() <= 257 && !k.chars().any(char::is_control))
        .ok_or_else(|| bad(C, "`key` (1 to 257 characters, as `models.installed` gives it) is required"))?;
    let Some(j) = &s.model_journal else {
        return Ok(json!({"database": false, "key": key, "events": []}));
    };
    let events = j.events(key).map_err(|e| bad(C, e))?;
    Ok(json!({"database": true, "key": key, "events": events}))
}

/// What the user has set for the model manager, read only (plan 1.8, E2e): the stores, the accepted
/// terms and the model chosen per capability. Changing them stays with the
/// commands that own them (`models.chooseStore`, `models.license.*`,
/// `models.capability.choose`).
fn settings(s: &mut Session, _: &Value) -> Result<Value> {
    let acceptances: Vec<Value> = s
        .prefs
        .model_acceptances
        .iter()
        .map(|(m, h, sc, a)| {
            let scope = match sc {
                Scope::Everywhere => json!("everywhere"),
                Scope::Project(r) => json!({"project": r}),
            };
            json!({"model": m, "weightSha256": h, "scope": scope, "acceptedAt": a.accepted_at})
        })
        .collect();
    let choices: Vec<Value> = s.prefs.model_choices.iter().map(|(c, m)| json!({"capability": c, "model": m.model, "revision": m.revision})).collect();
    let behaviours = &s.prefs.model_behaviours;
    let run_approvals: Vec<Value> = s
        .prefs
        .model_run_approvals
        .iter()
        .map(|a| json!({"model": a.model, "weightSha256": a.weight_sha256, "module": a.module, "approvedAt": a.approved_at}))
        .collect();
    Ok(json!({"stores": s.model_stores(), "acceptances": acceptances, "choices": choices, "runApprovals": run_approvals, "behaviours": behaviours}))
}

fn choose(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_p(p, "path").ok_or_else(|| bad("models.chooseStore", "`path` is required"))?;
    // a fixed folder (`CFA4_MODELS_ROOT`) is checked before anything is created elsewhere
    if s.models_root.is_some() {
        let fixed = s.model_stores().into_iter().next().unwrap_or_default();
        if Path::new(path).canonicalize().ok().as_deref() != Some(Path::new(&fixed)) {
            return Err(bad("models.chooseStore", format!("{} fixes the model store of this run", crate::models_root::ENV)));
        }
    }
    let loc = StoreLocation::choose(Path::new(path), u64_p(p, "neededBytes").unwrap_or(0)).map_err(|e| model_err("models.chooseStore", e))?;
    let root = loc.root().to_string_lossy().to_string();
    if s.models_root.is_some() {
        if let Some(j) = &s.model_journal {
            j.store_chosen(&root);
        }
        return Ok(json!({"index": 0, "root": root, "hardlinks": cfa4_ai_models::view::can_link(&loc)}));
    }
    let index = match s.prefs.model_stores.iter().position(|r| *r == root) {
        Some(i) => i,
        None => {
            let mut prefs = s.prefs.clone();
            prefs.model_stores.push(root.clone());
            s.set_prefs(prefs).map_err(|e| EngineError::Other(format!("saving preferences: {e}")))?;
            if let Some(j) = &s.model_journal {
                j.store_chosen(&root);
            }
            s.prefs.model_stores.len().saturating_sub(1)
        }
    };
    Ok(json!({"index": index, "root": root, "hardlinks": cfa4_ai_models::view::can_link(&loc)}))
}

pub(crate) fn index_p(p: &Value, key: &str, cmd: &str) -> Result<usize> {
    u64_p(p, key).and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad(cmd, format!("`{key}` (a store index) is required")))
}

/// The store at a saved slot, re-checked now; an unmounted root is refused, not removed.
pub(crate) fn open_store(s: &Session, index: usize, cmd: &str) -> Result<StoreLocation> {
    let stores = s.model_stores();
    let root = stores.get(index).ok_or_else(|| bad(cmd, "no such store: the user must choose one first"))?;
    StoreLocation::choose(Path::new(root), 0).map_err(|e| model_err(cmd, format!("store `{root}` is unavailable: {e}")))
}

fn move_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.moveModel";
    let hash = Sha256Hex::parse(str_p(p, "hash").unwrap_or("")).map_err(|e| model_err(C, e))?;
    let (from, to) = (index_p(p, "from", C)?, index_p(p, "to", C)?);
    let (a, b) = (open_store(s, from, C)?, open_store(s, to, C)?);
    // No model use is tracked in the engine yet; the caller must not move a model that a job runs.
    if let Some(answer) = crate::models_package::move_if_package(s, &hash, &a, &b)? {
        return Ok(answer);
    }
    let moved = move_model(&a, &b, &hash, &|_| false).map_err(|e| model_err(C, e))?;
    if let Some(j) = &s.model_journal {
        j.moved(hash.as_str(), &a.root().to_string_lossy(), &b.root().to_string_lossy());
    }
    Ok(json!({"hash": hash.as_str(), "result": format!("{moved:?}")}))
}

/// The modelscan program the user installed (`CFA4_MODELSCAN`, an absolute path), if any. Without
/// it a pickle or HDF5 file is refused after the download; the other formats still import.
pub(crate) fn scanner() -> Option<ModelscanRunner> {
    let path = std::path::PathBuf::from(std::env::var_os("CFA4_MODELSCAN")?);
    path.is_absolute().then(|| ModelscanRunner::new(path, std::time::Duration::from_secs(300)))
}

pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Downloads one model into a store the user chose, on the user's explicit command only. A model
/// whose weights or dataset terms are unclear is refused until the user accepted them with the
/// `human_only` command `models.license.accept` (one time per model and weights hash).
fn download(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.download";
    let rec: ModelRecord = serde_json::from_value(p.get("record").cloned().ok_or_else(|| bad(C, "`record` is required"))?).map_err(|e| model_err(C, e))?;
    let store = open_store(s, index_p(p, "store", C)?, C)?;
    let project = str_p(p, "project");
    if p.get("acceptTerms").is_some() {
        // E5a (plan 1.7, R5.12): accepting terms is a human decision, not a flag any caller can pass.
        return Err(bad(C, "`acceptTerms` was removed: the user accepts with the human_only command `models.license.accept`"));
    }
    let plan = plan_download(&rec, &store, &s.prefs.model_acceptances, project).map_err(|e| {
        if matches!(e, cfa4_ai_models::ModelError::NotAccepted(_)) {
            crate::models_license::remember(&s.license_pending, &rec, project);
        }
        model_err(C, e)
    })?;
    // the label travels with the model: what is already known wins over a looser claim
    crate::models_behaviour::remember(s, &rec)?;
    let mut rec = rec;
    rec.behaviour = crate::models_behaviour::label_of(s, rec.id.as_str(), rec.revision.as_str()).or(rec.behaviour);
    if plan.files.is_empty() && !rec.is_package() {
        // already in this store: make sure the database knows it too
        if let Some(j) = &s.model_journal {
            let mut installed = rec.clone();
            installed.state = ModelState::Installed;
            j.imported(&installed, &store.root().to_string_lossy());
        }
        return Ok(json!({"model": rec.id.as_str(), "downloaded": 0, "results": []}));
    }
    let files: Vec<(String, String, String, u64)> = plan.files.iter().map(|f| (f.name.clone(), f.url.clone(), f.sha256.as_str().to_owned(), f.size)).collect();
    if p.get("wait").and_then(Value::as_bool) == Some(true) || cfg!(target_arch = "wasm32") {
        return fetch_and_finish(&store, &rec, &plan, files, None, s.model_journal.as_ref()).map_err(|e| bad(C, e));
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
    let journal = s.model_journal.clone();
    let run = crate::export_tools::guard_job(progress, result, move || {
        use std::sync::atomic::Ordering;
        let t0 = web_time::Instant::now();
        let outcome = fetch_and_finish(&store, &rec, &plan, files, Some(&prog), journal.as_ref());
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
    s.model_jobs.push((id, model.clone()));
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
    journal: Option<&Arc<dyn ModelJournal>>,
) -> std::result::Result<Value, String> {
    use std::sync::atomic::Ordering;
    if let Some(p) = progress {
        p.total.store(files.iter().map(|f| f.3).fold(0_u64, u64::saturating_add), Ordering::Relaxed);
    }
    if !files.is_empty() {
        crate::security::download(&plan.dir, files, &mut |done, _total, file| {
            if let Some(p) = progress {
                p.done.store(done, Ordering::Relaxed);
                *p.status.lock().unwrap_or_else(|e| e.into_inner()) = file.to_owned();
                return !p.cancel.load(Ordering::Relaxed);
            }
            true
        })?;
    }
    if rec.is_package() {
        let name = crate::models_import::staging_name();
        let (staged, report, outcome) = cfa4_ai_models::finish_package(store, rec, plan, &name, &[]).map_err(|e| e.to_string())?;
        let mut v = crate::models_import::settle(rec.clone(), store, &staged, &report, &outcome, journal)?;
        if let Some(object) = v.as_object_mut() {
            object.insert("downloaded".to_owned(), plan.files.len().into());
        }
        return Ok(v);
    }
    let runner = scanner();
    let outcomes = finish_download(store, rec, plan, runner.as_ref().map(|r| r as &dyn Scanner), &[]).map_err(|e| e.to_string())?;
    journal_import(journal, rec, &outcomes, &store.root().to_string_lossy());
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
    // `file`: a GGUF on this computer, judged from its header (6a.8); otherwise `model` names a listed model.
    let file = str_p(p, "file");
    let model = str_p(p, "model").or(file).ok_or_else(|| bad(C, "`model` or `file` is required"))?;
    let kind = match str_p(p, "kind").unwrap_or("language") {
        "language" => ModelKind::Language,
        "embedding" => ModelKind::Embedding,
        "other" => ModelKind::Other,
        k => return Err(bad(C, format!("unknown kind `{k}` (language, embedding, other)"))),
    };
    // `detect: true` (E5b): what is not given comes from this machine (`models.resources`); a given value always wins.
    let detected = (p.get("detect").and_then(Value::as_bool) == Some(true)).then(|| crate::models_resources::derive(&crate::models_resources::probe_now().0));
    let ram = match (p.get("ramGb"), detected.as_ref().and_then(|d| d.ram_gb)) {
        (None | Some(Value::Null), Some(v)) => v,
        _ => f64_p(p, "ramGb").filter(|v| v.is_finite() && *v > 0.0).ok_or_else(|| bad(C, "`ramGb` must be a positive number"))?,
    };
    let cores = match (p.get("cpuCores"), detected.as_ref().and_then(|d| d.cpu_cores)) {
        (None | Some(Value::Null), Some(n)) => n,
        _ => u64_p(p, "cpuCores")
            .and_then(|v| usize::try_from(v).ok())
            .filter(|c| (1..=4096).contains(c))
            .ok_or_else(|| bad(C, "`cpuCores` must be 1 to 4096"))?,
    };
    let vram = match p.get("vramGb") {
        None | Some(Value::Null) => detected.as_ref().and_then(|d| d.vram_gb),
        Some(v) => Some(v.as_f64().filter(|x| x.is_finite() && *x > 0.0).ok_or_else(|| bad(C, "`vramGb` must be a positive number"))?),
    };
    let hw = Hardware { ram_gb: ram, cpu_cores: cores, vram_gb: vram };
    let (verdict, mismatch, gguf) = match file {
        Some(file) => {
            let measured = Measured { memory_gb: f64_p(p, "measuredRamGb"), tokens_per_s: f64_p(p, "measuredTokensPerS") };
            let (verdict, report) = crate::models_gguf::report(std::path::Path::new(file), measured, &hw);
            (verdict, Vec::new(), Some(report))
        }
        None => {
            let (verdict, mismatch) = Engine::new().verdict(model, kind, &hw);
            (verdict, mismatch, None)
        }
    };
    let mut out = json!({"model": model, "verdict": verdict, "differsFromDetection": mismatch});
    if let Some(report) = gguf {
        out["gguf"] = report;
    }
    Ok(out)
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        q("models.stores", "Model Stores", "{}", list),
        q("models.installed", "Installed Models", r#"{"key":string?}"#, installed),
        q("models.tensors", "Model Tensor List", r#"{"key":string,"search":string?}"#, crate::models_card::tensors),
        q("models.history", "Model State History", r#"{"key":string}"#, history),
        q("models.settings", "Model Manager Settings", "{}", settings),
        q("models.chooseStore", "Choose Model Store", r#"{"path":string,"neededBytes":int?}"#, choose),
        q("models.usage", "Model Permissions and Choices", r#"{"key":string}"#, crate::models_remove::usage),
        q("models.remove", "Remove Installed Model (human only)", r#"{"key":string}"#, crate::models_remove::remove),
        q("models.package.view", "Open Model Folder for a Runner", r#"{"package":sha256,"store":int}"#, crate::models_package::package_view),
        q("models.moveModel", "Move Model Between Stores", r#"{"hash":sha256,"from":int,"to":int}"#, move_cmd),
        q("models.download", "Download Model", r#"{"record":ModelRecord,"store":int,"project":string?,"wait":bool=false}"#, download),
        q(
            "models.fit",
            "Language Model Fit (llmfit)",
            r#"{"model":string?,"file":path?,"measuredRamGb":f?,"measuredTokensPerS":f?,"kind":"language"|"embedding"|"other"="language","ramGb":f?,"cpuCores":int?,"vramGb":f?,"detect":bool=false}"#,
            fit,
        ),
    ]
}
