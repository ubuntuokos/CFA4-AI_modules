//! `models.import` (CFA4-NVIDIA-BUILD-MODEL-MANAGER-001 plan 1.12, 6m.2, F3-b): a model file, or a
//! model folder (CFA4-MODEL-MANAGER-001 15.3/E), that the user already has on this computer goes into
//! a store the user chose.
//!
//! The engine measures the size, the SHA-256 and the real format itself, copies the file into the
//! store's staging area and runs the same import steps as a download ([`import_staged`]). The source
//! URL is what the user states, so the record is `unverified`. Nothing here downloads, runs a model or
//! approves anything, and the user's own file is only read.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use cfa4_ai_models::manifest::ManifestFile;
use cfa4_ai_models::package::{self, PackageOutcome, PackageReport, Preview};
use cfa4_ai_models::{
    Acceptances, Artifact, FileKind, ImportOutcome, LicenseInfo, LicenseText, ModelFormat, ModelId, ModelRecord, ModelState, Refusal, Revision, Scanner,
    Sha256Hex, Source, SourceStatus, SourceTrust, StoreLocation, Verification, import_staged, sha256_file,
};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::models::{FileDetail, ModelCheck, ModelJournal};
use crate::models_license::PendingList;
use crate::{Result, Session};

const C: &str = "models.import";
/// The longest text kept in one column of `ai.verification`.
const MAX_CHECK_TEXT: usize = 1024;
const CHUNK: usize = 1 << 20;

/// What the caller stated; size, hash and format are filled in from the file.
pub(crate) struct Request {
    source_file: PathBuf,
    size: u64,
    /// The extension of the user's file: format detection needs it for ONNX.
    extension: Option<String>,
    record: ModelRecord,
    expected: Option<Sha256Hex>,
    project: Option<String>,
}

impl Request {
    pub(crate) fn model_id(&self) -> &str {
        self.record.id.as_str()
    }
}

fn extension_of(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 16 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase)
        .filter(|e| e != "part")
}

/// The fields the user states about a model, for one file or a folder. The record has a
/// placeholder artifact that the caller replaces with what it measures.
fn stated_record(p: &Value, placeholder: Artifact) -> Result<ModelRecord> {
    let need = |key: &str| str_p(p, key).map(str::trim).filter(|v| !v.is_empty()).ok_or_else(|| bad(C, format!("`{key}` is required")));
    let invalid = |e: cfa4_ai_models::ModelError| bad(C, e.to_string());
    let licence = |key: &str| LicenseText::new(str_p(p, key).map(str::trim).filter(|v| !v.is_empty()).unwrap_or("unknown")).map_err(invalid);
    let record = ModelRecord {
        id: ModelId::new(need("id")?).map_err(invalid)?,
        family: need("family")?.to_owned(),
        revision: Revision::new(need("revision")?).map_err(invalid)?,
        source: Source { url: need("sourceUrl")?.to_owned(), trust: SourceTrust::Unverified, status: SourceStatus::Ok },
        license: LicenseInfo {
            weights: licence("licenseWeights")?,
            dataset: licence("licenseDataset")?,
            code: licence("licenseCode")?,
            dependencies: licence("licenseDependencies")?,
        },
        artifacts: vec![placeholder],
        capabilities: vec![need("capability")?.to_owned()],
        state: ModelState::Discovered,
        vram_mib: None,
        ram_mib: None,
        behaviour: None,
    };
    record.validate().map_err(invalid)?;
    Ok(record)
}

fn placeholder(file_name: String, size_bytes: u64) -> Result<Artifact> {
    let sha256 = Sha256Hex::parse(&"0".repeat(64)).map_err(|e| bad(C, e.to_string()))?;
    Ok(Artifact { file_name, format: ModelFormat::Safetensors, sha256, size_bytes, precision: None, quantization: None })
}

fn source_path(p: &Value) -> Result<PathBuf> {
    let path = PathBuf::from(str_p(p, "path").filter(|v| !v.is_empty()).ok_or_else(|| bad(C, "`path` is required"))?);
    if !path.is_absolute() {
        return Err(bad(C, "`path` must be an absolute path"));
    }
    Ok(path)
}

/// Every mandatory field is checked here, before anything is written.
pub(crate) fn request(p: &Value) -> Result<Request> {
    let source_file = source_path(p)?;
    // `metadata` first: opening a pipe or a device could block or never end.
    let meta = fs::metadata(&source_file).map_err(|e| bad(C, format!("the file cannot be read: {e}")))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(bad(C, "`path` must be a regular file that is not empty, or a model folder"));
    }
    let expected = match str_p(p, "expectedSha256").map(str::trim).filter(|v| !v.is_empty()) {
        Some(h) => Some(Sha256Hex::parse(&h.to_ascii_lowercase()).map_err(|e| bad(C, e.to_string()))?),
        None => None,
    };
    let file_name = source_file.file_name().and_then(|n| n.to_str()).ok_or_else(|| bad(C, "the file name is not readable text"))?.to_owned();
    let mut record = stated_record(p, placeholder(file_name, meta.len())?)?;
    record.state = ModelState::Verifying;
    Ok(Request { extension: extension_of(&source_file), source_file, size: meta.len(), record, expected, project: str_p(p, "project").map(str::to_owned) })
}

/// The copy in staging. It is removed unless the import moved it (promoted or quarantined), so a
/// refusal, an error or a cancel leaves nothing half done in the store.
struct Staged(PathBuf);

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// A name in the staging area that no other import uses.
pub(crate) fn staging_name() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("import-{}-{nanos}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

fn copy(req: &Request, store: &StoreLocation, progress: Option<&cfa4_export::Progress>) -> std::result::Result<(String, Staged), String> {
    let mut name = staging_name();
    if let Some(ext) = &req.extension {
        name.push('.');
        name.push_str(ext);
    }
    let dst = store.staging_dir().join(&name);
    let mut from = fs::File::open(&req.source_file).map_err(|e| format!("the file cannot be read: {e}"))?;
    let mut to = fs::OpenOptions::new().write(true).create_new(true).open(&dst).map_err(|e| format!("the store is not writable: {e}"))?;
    let staged = Staged(dst);
    if let Some(p) = progress {
        p.total.store(req.size, Ordering::Relaxed);
    }
    let mut buf = vec![0_u8; CHUNK];
    let mut done = 0_u64;
    loop {
        if progress.is_some_and(|p| p.cancel.load(Ordering::Relaxed)) {
            return Err("cancelled".to_owned());
        }
        let n = from.read(&mut buf).map_err(|e| format!("the file cannot be read: {e}"))?;
        if n == 0 {
            break;
        }
        done = done.saturating_add(n as u64);
        if done > req.size {
            return Err("the file changed while it was copied".to_owned());
        }
        to.write_all(buf.get(..n).unwrap_or_default()).map_err(|e| format!("the store is not writable: {e}"))?;
        if let Some(p) = progress {
            p.done.store(done, Ordering::Relaxed);
        }
    }
    if done != req.size {
        return Err("the file changed while it was copied".to_owned());
    }
    to.sync_all().map_err(|e| format!("the store is not writable: {e}"))?;
    Ok((name, staged))
}

/// What the checks found, for `ai.verification`.
fn checks(rec: &ModelRecord, expected: Option<&Sha256Hex>, format_passed: bool, format_detail: String, verdict: Option<String>) -> Vec<ModelCheck> {
    let Some(a) = rec.artifacts.first() else { return Vec::new() };
    let cut = |s: String| s.chars().take(MAX_CHECK_TEXT).collect::<String>();
    let row = |kind, result, claimed: Option<String>, measured: Option<String>, detail: String| ModelCheck {
        sha256: a.sha256.as_str().to_owned(),
        kind,
        result,
        claimed: claimed.map(cut),
        measured: measured.map(cut),
        detail: cut(detail),
        verdict: None,
    };
    let l = &rec.license;
    let terms = format!("weights={}; dataset={}; code={}; dependencies={}", l.weights.as_str(), l.dataset.as_str(), l.code.as_str(), l.dependencies.as_str());
    let (licence, accepted) = if l.warnings().is_empty() { ("pass", String::new()) } else { ("unknown", "unclear terms accepted by the user".to_owned()) };
    vec![
        // without a stated hash there is nothing to compare the measured one with
        row(
            "hash",
            if expected.is_some() { "pass" } else { "unknown" },
            expected.map(|h| h.as_str().to_owned()),
            Some(a.sha256.as_str().to_owned()),
            String::new(),
        ),
        ModelCheck {
            verdict,
            ..row(
                "format",
                if format_passed { "pass" } else { "fail" },
                None,
                serde_json::to_value(a.format).ok().and_then(|v| v.as_str().map(str::to_owned)),
                format_detail,
            )
        },
        row("license", licence, Some(terms), None, accepted),
    ]
}

/// The inspector's verdict as stored; `None` for a format with no inspector.
fn verdict_name(v: &Verification) -> Option<String> {
    let verdict = v.gguf.as_ref().map(|r| r.verdict).or_else(|| v.safetensors.as_ref().map(|r| r.verdict))?;
    serde_json::to_value(verdict).ok()?.as_str().map(str::to_owned)
}

/// The whole import, off the session: copy, measure, check, record.
pub(crate) fn run(
    mut req: Request,
    store: &StoreLocation,
    acceptances: &Acceptances,
    pending: &PendingList,
    journal: Option<&Arc<dyn ModelJournal>>,
    progress: Option<&cfa4_export::Progress>,
) -> std::result::Result<Value, String> {
    let (name, staged) = copy(&req, store, progress)?;
    let (sha256, _) = sha256_file(&staged.0).map_err(|e| e.to_string())?;
    if req.expected.as_ref().is_some_and(|h| h != &sha256) {
        return Err(format!("the SHA-256 of the file is {}, not the expected one", sha256.as_str()));
    }
    let mut head = Vec::new();
    fs::File::open(&staged.0).and_then(|f| f.take(64).read_to_end(&mut head)).map_err(|e| e.to_string())?;
    let format = ModelFormat::detect(&head, req.extension.as_deref());
    let result = |rec: &ModelRecord, status: &str, detail: String| json!({"model": rec.id.as_str(), "results": [{"sha256": sha256.as_str(), "status": status, "detail": detail}]});
    if format == ModelFormat::Unknown {
        return Ok(result(&req.record, "refused", "unknown file format".to_owned()));
    }
    let Some(a) = req.record.artifacts.first_mut() else { return Err("the record has no file".to_owned()) };
    a.sha256 = sha256.clone();
    a.format = format;
    let artifact = a.clone();
    req.record.validate().map_err(|e| e.to_string())?;
    if acceptances.needs_acceptance(&req.record, req.project.as_deref()) {
        crate::models_license::remember(pending, &req.record, req.project.as_deref());
        return Err(cfa4_ai_models::ModelError::NotAccepted(req.record.id.as_str().to_owned()).to_string());
    }
    let runner = crate::models::scanner();
    let outcome = import_staged(store, &name, &req.record.id, &artifact, runner.as_ref().map(|r| r as &dyn Scanner), &[]).map_err(|e| e.to_string())?;
    let (status, detail, state) = match &outcome {
        ImportOutcome::Installed { .. } => ("installed", String::new(), ModelState::Installed),
        ImportOutcome::AlreadyPresent { .. } => ("alreadyPresent", String::new(), ModelState::Installed),
        ImportOutcome::Quarantined { findings, .. } => {
            let what = findings.iter().map(|f| f.description.as_str()).collect::<Vec<_>>().join("; ");
            ("quarantined", what, ModelState::Quarantined)
        }
        ImportOutcome::Refused { reason: Refusal::NeedsConversion, .. } => {
            return Ok(result(&req.record, "refused", "NeedsConversion: pickle weights are converted to safetensors first (models.convert)".to_owned()));
        }
        ImportOutcome::Refused { reason, .. } => return Ok(result(&req.record, "refused", format!("{reason:?}"))),
    };
    if let Some(j) = journal {
        req.record.state = state;
        j.imported(&req.record, &store.root().to_string_lossy());
        let verdict = match &outcome {
            ImportOutcome::Installed { verification, .. } | ImportOutcome::Quarantined { verification, .. } => verdict_name(verification),
            _ => None,
        };
        j.verified(req.record.id.as_str(), &checks(&req.record, req.expected.as_ref(), state == ModelState::Installed, detail.clone(), verdict));
    }
    Ok(result(&req.record, status, detail))
}

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    if source_path(p)?.is_dir() {
        return import_folder(s, p);
    }
    let req = request(p)?;
    let index = crate::models::index_p(p, "store", C)?;
    let store = crate::models::open_store(s, index, C)?;
    // room for the copy, on top of the margin every store keeps
    StoreLocation::choose(store.root(), req.size).map_err(|e| bad(C, e.to_string()))?;
    let acceptances = s.prefs.model_acceptances.clone();
    let pending = s.license_pending.clone();
    let journal = s.model_journal.clone();
    let model = req.record.id.as_str().to_owned();
    let wait = p.get("wait").and_then(Value::as_bool) == Some(true);
    start(s, model, wait, move |progress| run(req, &store, &acceptances, &pending, journal.as_ref(), progress))
}

/// Runs the import now (`wait`) or as a background job that `jobs.list` shows and `jobs.cancel` stops.
pub(crate) fn start(
    s: &mut Session,
    model: String,
    wait: bool,
    work: impl FnOnce(Option<&cfa4_export::Progress>) -> std::result::Result<Value, String> + Send + 'static,
) -> Result<Value> {
    let mut answer = start_job(s, C, format!("Import model {model}"), wait, work)?;
    if let Some(map) = answer.as_object_mut().filter(|_| !wait) {
        map.insert("model".to_owned(), json!(model));
    }
    Ok(answer)
}

/// A background job of the model manager: `command` names it in errors, `label` in the job list.
pub(crate) fn start_job(
    s: &mut Session,
    command: &'static str,
    label: String,
    wait: bool,
    work: impl FnOnce(Option<&cfa4_export::Progress>) -> std::result::Result<Value, String> + Send + 'static,
) -> Result<Value> {
    if wait {
        return work(None).map_err(|e| bad(command, e));
    }
    let id = s.jobs.iter().map(|j| j.id).max().unwrap_or(0) + 1;
    let job = crate::Job { id, label, progress: Default::default(), result: Default::default() };
    let (progress, outcome) = (job.progress.clone(), job.result.clone());
    let (prog, res) = (progress.clone(), outcome.clone());
    let body = crate::export_tools::guard_job(progress, outcome, move || {
        let t0 = web_time::Instant::now();
        let done = work(Some(&prog));
        let lock = |m: &Mutex<String>, v: &str| *m.lock().unwrap_or_else(|x| x.into_inner()) = v.to_owned();
        let r = match done {
            Ok(v) => {
                let text = v.to_string();
                lock(&prog.status, &text);
                Ok(cfa4_export::Report {
                    path: String::new(),
                    frames: 0,
                    seconds: t0.elapsed().as_secs_f64(),
                    bytes: prog.done.load(Ordering::Relaxed),
                    render_fps: 0.0,
                    extra_files: Vec::new(),
                })
            }
            Err(e) => {
                lock(&prog.status, &e);
                *prog.error.lock().unwrap_or_else(|x| x.into_inner()) = Some(e.clone());
                Err(e)
            }
        };
        prog.finished.store(true, Ordering::Relaxed);
        *res.lock().unwrap_or_else(|x| x.into_inner()) = Some(r);
    });
    s.jobs.push(job);
    crate::background::start(s, id, crate::background::Need::background(512, 1), "cfa4-model-import", body)?;
    Ok(json!({"job": id, "poll": "jobs.list", "cancel": "jobs.cancel"}))
}

/// The same command for a model folder (CFA4-MODEL-MANAGER-001 15.3/E): all of it is installed, or
/// none of it.
fn import_folder(s: &mut Session, p: &Value) -> Result<Value> {
    let folder = source_path(p)?;
    if str_p(p, "expectedSha256").is_some_and(|h| !h.trim().is_empty()) {
        return Err(bad(C, "`expectedSha256` is for one file, not for a folder"));
    }
    let seen = package::preview(&folder).map_err(|e| bad(C, e.to_string()))?;
    if !seen.has_weights() {
        let why = if seen.needs_conversion { "the weights are pickle files: they must be converted first" } else { "the folder holds no model weights" };
        return Err(bad(C, why));
    }
    // checks the stated fields before anything is written
    let record = stated_record(p, placeholder("model.safetensors".to_owned(), 1)?)?;
    let index = crate::models::index_p(p, "store", C)?;
    let store = crate::models::open_store(s, index, C)?;
    StoreLocation::choose(store.root(), seen.total_bytes).map_err(|e| bad(C, e.to_string()))?;
    let acceptances = s.prefs.model_acceptances.clone();
    let pending = s.license_pending.clone();
    let journal = s.model_journal.clone();
    let project = str_p(p, "project").map(str::to_owned);
    let model = record.id.as_str().to_owned();
    let wait = p.get("wait").and_then(Value::as_bool) == Some(true);
    start(s, model, wait, move |progress| run_folder(record, &folder, &seen, &store, &acceptances, &pending, project.as_deref(), journal.as_ref(), progress))
}

#[allow(clippy::too_many_arguments)]
fn run_folder(
    mut record: ModelRecord,
    folder: &Path,
    seen: &Preview,
    store: &StoreLocation,
    acceptances: &Acceptances,
    pending: &PendingList,
    project: Option<&str>,
    journal: Option<&Arc<dyn ModelJournal>>,
    progress: Option<&cfa4_export::Progress>,
) -> std::result::Result<Value, String> {
    if let Some(p) = progress {
        p.total.store(seen.total_bytes, Ordering::Relaxed);
    }
    let staged = package::stage(folder, seen, store, &staging_name(), &mut |done| {
        progress.is_none_or(|p| {
            p.done.store(done, Ordering::Relaxed);
            !p.cancel.load(Ordering::Relaxed)
        })
    })
    .map_err(|e| e.to_string())?;
    let report = package::check(staged.dir(), staged.manifest()).map_err(|e| e.to_string())?;
    // Weights first: whatever takes the first file of a model gets weights, not a configuration.
    let mut files: Vec<&ManifestFile> = staged.manifest().files().iter().collect();
    files.sort_by_key(|f| f.kind == FileKind::Data);
    record.artifacts = files
        .iter()
        .map(|f| Artifact {
            file_name: f.file_name.clone(),
            format: match f.kind {
                FileKind::Weights(format) => format,
                FileKind::Data => ModelFormat::Unknown,
            },
            sha256: f.sha256.clone(),
            size_bytes: f.size_bytes,
            precision: None,
            quantization: None,
        })
        .collect();
    record.state = ModelState::Verifying;
    record.validate().map_err(|e| e.to_string())?;
    if acceptances.needs_acceptance(&record, project) {
        crate::models_license::remember(pending, &record, project);
        return Err(cfa4_ai_models::ModelError::NotAccepted(record.id.as_str().to_owned()).to_string());
    }
    let outcome = package::finish(store, &staged, &report, &record.id, &[]).map_err(|e| e.to_string())?;
    settle(record, store, &staged, &report, &outcome, journal)
}

/// Records how a checked model folder ended, and says it.
pub(crate) fn settle(
    mut record: ModelRecord,
    store: &StoreLocation,
    staged: &package::Staged,
    report: &PackageReport,
    outcome: &PackageOutcome,
    journal: Option<&Arc<dyn ModelJournal>>,
) -> std::result::Result<Value, String> {
    let digest = staged.manifest().digest().map_err(|e| e.to_string())?;
    let (status, state) = match outcome {
        PackageOutcome::Installed => ("installed", ModelState::Installed),
        PackageOutcome::Quarantined(_) => ("quarantined", ModelState::Quarantined),
    };
    let findings: Vec<Value> = report
        .findings
        .iter()
        .map(|f| json!({"file": f.path, "id": f.finding.id, "severity": f.finding.severity, "description": f.finding.description}))
        .collect();
    if let Some(j) = journal {
        record.state = state;
        let details: Vec<FileDetail> = record
            .artifacts
            .iter()
            .map(|a| FileDetail {
                file_name: a.file_name.clone(),
                shard_no: report.shard_numbers.get(&a.file_name).copied(),
                inspection: inspection_of(report, &a.file_name),
            })
            .collect();
        j.imported_package(&record, &store.root().to_string_lossy(), &details);
        j.verified(record.id.as_str(), &package_checks(&record, report, state));
    }
    let detail = report.findings.iter().map(|f| format!("{}: {}", f.path, f.finding.description)).collect::<Vec<_>>().join("; ");
    Ok(json!({"model": record.id.as_str(), "package": digest.as_str(), "findings": findings,
              "results": [{"sha256": digest.as_str(), "status": status, "detail": detail}]}))
}

/// What is kept about one file: its inspection, and every finding about it (data files have
/// findings only), so the data sheet can name them all.
fn inspection_of(report: &PackageReport, file: &str) -> Option<Value> {
    let read = report.inspections.get(file).cloned();
    let found: Vec<&cfa4_ai_models::package::FileFinding> = report.findings.iter().filter(|f| f.path == file).collect();
    let Some(worst) = found.iter().map(|f| f.finding.severity).max_by_key(|s| *s as u8) else { return read };
    let mut value = read.unwrap_or_else(|| json!({"verdict": if worst == cfa4_ai_models::import::Severity::Critical { "malicious" } else { "suspicious" }}));
    if let Some(object) = value.as_object_mut()
        && !object.contains_key("findings")
    {
        object.insert("findings".to_owned(), json!(found.iter().map(|f| &f.finding).collect::<Vec<_>>()));
    }
    Some(value)
}

/// One format check per weights file, with what was found about it, and one licence check.
fn package_checks(rec: &ModelRecord, report: &PackageReport, state: ModelState) -> Vec<ModelCheck> {
    let mut out = Vec::new();
    for a in rec.artifacts.iter().filter(|a| a.format != ModelFormat::Unknown) {
        let mut one = rec.clone();
        one.artifacts = vec![a.clone()];
        let detail = report.findings.iter().filter(|f| f.path == a.file_name).map(|f| f.finding.description.as_str()).collect::<Vec<_>>().join("; ");
        // the licence is the model's, so one row of it is enough
        let first = out.is_empty();
        let verdict = report.inspections.get(&a.file_name).and_then(|i| i.get("verdict")).and_then(Value::as_str).map(str::to_owned);
        out.extend(
            checks(&one, None, state == ModelState::Installed, detail, verdict).into_iter().filter(|c| c.kind == "format" || c.kind == "license" && first),
        );
    }
    out
}

fn preview(_: &mut Session, p: &Value) -> Result<Value> {
    const P: &str = "models.package.preview";
    let path = PathBuf::from(str_p(p, "path").filter(|v| !v.is_empty()).ok_or_else(|| bad(P, "`path` is required"))?);
    if !path.is_absolute() {
        return Err(bad(P, "`path` must be an absolute path"));
    }
    let seen = package::preview(&path).map_err(|e| bad(P, e.to_string()))?;
    serde_json::to_value(seen).map_err(|e| bad(P, e.to_string()))
}

pub fn commands() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "models.package.preview",
            label: "Preview Model Folder",
            menu: &[],
            shortcut: None,
            params: r#"{"path":path}"#,
            enabled: always,
            run: preview,
            journal: false,
        },
        CommandSpec {
            id: C,
            label: "Import Model",
            menu: &[],
            shortcut: None,
            params: r#"{"path":path,"store":int,"id":string,"revision":string,"family":string,"sourceUrl":url,"capability":string,"licenseWeights":string?,"licenseDataset":string?,"licenseCode":string?,"licenseDependencies":string?,"expectedSha256":sha256?,"project":string?,"wait":bool=false}"#,
            enabled: always,
            run: import,
            journal: false,
        },
    ]
}
