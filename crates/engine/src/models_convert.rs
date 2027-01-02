//! `models.convert` (CFA4-MODEL-MANAGER-001 15.3/F, ST-6): a pickle model file becomes a
//! safetensors file, on the user's command only. First the scanner of 6b reads it, then the
//! converter runs confined. The result waits in the store's staging area; only the user's own
//! approval (`models.convert.approve`, `human_only`) installs it, and only the new file is ever
//! installed. The original is not changed.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use cfa4_ai_models::convert::{Converted, Converter};
use cfa4_ai_models::{ModelFormat, ScanOutcome, Scanner, StoreLocation};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::models::{index_p, open_store};
use crate::{Result, Session};

const C: &str = "models.convert";
const RECORD: &str = "conversion.json";
const PREFIX: &str = "convert-";
/// Conversion of a large file can take long; a hang still ends.
const TIMEOUT: Duration = Duration::from_secs(3600);

/// The launcher next to this program (or `CFA4_CONVERT_LAUNCHER`) and the interpreter of the
/// user's pinned PyTorch environment (`CFA4_CONVERT_PYTHON`).
fn converter() -> Result<Converter> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let beside = || std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("cfa4-convert-launch"))).filter(|p| p.is_file());
    let launcher = var("CFA4_CONVERT_LAUNCHER").or_else(beside).ok_or_else(|| bad(C, "`cfa4-convert-launch` is not installed"))?;
    let python = var("CFA4_CONVERT_PYTHON").ok_or_else(|| bad(C, "set CFA4_CONVERT_PYTHON to the interpreter of the PyTorch environment (workers/pytorch)"))?;
    Ok(Converter { launcher, python, timeout: TIMEOUT })
}

/// The folder of a conversion; the id is one of its own plain names.
pub(crate) fn folder(store: &StoreLocation, id: &str, cmd: &str) -> Result<PathBuf> {
    let plain = id.starts_with(PREFIX) && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let dir = store.staging_dir().join(id);
    if !plain || !dir.is_dir() {
        return Err(bad(cmd, "no such conversion in this store"));
    }
    Ok(dir)
}

pub(crate) fn read_record(dir: &Path, cmd: &str) -> Result<Converted> {
    let mut text = String::new();
    fs::File::open(dir.join(RECORD)).and_then(|f| f.take(1 << 20).read_to_string(&mut text)).map_err(|_| bad(cmd, "the conversion did not finish"))?;
    serde_json::from_str(&text).map_err(|e| bad(cmd, e.to_string()))
}

fn scan(source: &Path, scanner: &dyn Scanner) -> std::result::Result<(), String> {
    match scanner.scan(source) {
        ScanOutcome::Clean => Ok(()),
        ScanOutcome::Issues(found) => {
            Err(format!("the scanner found: {}", found.iter().take(16).map(|f| f.description.as_str()).collect::<Vec<_>>().join("; ")))
        }
        ScanOutcome::Unsupported => Err("the scanner does not cover this file".to_owned()),
        ScanOutcome::Error(e) => Err(format!("the scan failed: {e}")),
    }
}

/// Scan, convert, keep the result for the user's decision. Nothing is left on an error.
fn convert_file(source: &Path, store: &StoreLocation, scanner: &dyn Scanner, converter: &Converter) -> std::result::Result<Value, String> {
    scan(source, scanner)?;
    let id = format!("{PREFIX}{}", crate::models_import::staging_name().trim_start_matches("import-"));
    let dir = store.staging_dir().join(&id);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let done = converter.convert(source, &dir).map_err(|e| e.to_string()).and_then(|done| {
        let text = serde_json::to_string(&done).map_err(|e| e.to_string())?;
        fs::write(dir.join(RECORD), text).map_err(|e| e.to_string())?;
        Ok(done)
    });
    match done {
        Ok(d) => Ok(json!({"conversion": id, "sha256": d.sha256.as_str(), "sizeBytes": d.size_bytes, "tensors": d.tensors,
            "shared": d.shared, "dropped": d.dropped})),
        Err(e) => {
            let _ = fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    let source = PathBuf::from(str_p(p, "path").unwrap_or(""));
    // `metadata` first: opening a pipe or a device could block or never end.
    if !source.is_absolute() || !fs::metadata(&source).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Err(bad(C, "`path` must be the absolute path of a model file"));
    }
    let mut head = Vec::new();
    fs::File::open(&source).and_then(|f| f.take(64).read_to_end(&mut head)).map_err(|e| bad(C, e.to_string()))?;
    let extension = source.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    if ModelFormat::detect(&head, extension.as_deref()) != ModelFormat::Pickle {
        return Err(bad(C, "only pickle weights are converted"));
    }
    let store = open_store(s, index_p(p, "store", C)?, C)?;
    let scanner = crate::models::scanner().ok_or_else(|| bad(C, "the scanner is not installed (CFA4_MODELSCAN): a pickle file is not read without it"))?;
    let converter = converter()?;
    let name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let wait = p.get("wait").and_then(Value::as_bool) == Some(true);
    crate::models_import::start(s, name, wait, move |_| convert_file(&source, &store, &scanner, &converter))
}

/// The user installs the converted file (`human_only`): it goes through the normal import, with
/// the model's data as stated here.
fn approve(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.convert.approve";
    let store = open_store(s, index_p(p, "store", C)?, C)?;
    let dir = folder(&store, str_p(p, "conversion").unwrap_or(""), C)?;
    let done = read_record(&dir, C)?;
    let mut params = p.clone();
    let Some(map) = params.as_object_mut() else { return Err(bad(C, "parameters must be an object")) };
    // only the file CFA4 checked is installed
    map.insert("path".into(), json!(dir.join("model.safetensors").to_string_lossy()));
    map.insert("expectedSha256".into(), json!(done.sha256.as_str()));
    let request = crate::models_import::request(&params)?;
    let key = request.model_id().to_owned();
    let journal = s.model_journal.clone();
    let answer = crate::models_import::run(request, &store, &s.prefs.model_acceptances, &s.license_pending, journal.as_ref(), None).map_err(|e| bad(C, e))?;
    let installed = answer.pointer("/results/0/status").and_then(Value::as_str).is_some_and(|st| st == "installed" || st == "alreadyPresent");
    if installed {
        if let Some(j) = &journal {
            j.converted(&key, done.source_sha256.as_str(), &done.torch);
        }
        let _ = fs::remove_dir_all(&dir);
    }
    Ok(answer)
}

/// Throws a conversion result away.
fn discard(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.convert.discard";
    let store = open_store(s, index_p(p, "store", C)?, C)?;
    let dir = folder(&store, str_p(p, "conversion").unwrap_or(""), C)?;
    fs::remove_dir_all(&dir).map_err(|e| bad(C, e.to_string()))?;
    Ok(json!({"discarded": true}))
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        q(C, "Convert Pickle Model to Safetensors", r#"{"path":path,"store":int,"wait":bool=false}"#, convert),
        q(
            "models.convert.approve",
            "Install Converted Model (human only)",
            r#"{"conversion":string,"store":int,"id":string,"revision":string,"family":string,"sourceUrl":url,"capability":string,"licenseWeights":string?,"licenseDataset":string?,"licenseCode":string?,"licenseDependencies":string?,"project":string?}"#,
            approve,
        ),
        q("models.convert.discard", "Discard Converted Model", r#"{"conversion":string,"store":int}"#, discard),
    ]
}

#[cfg(test)]
#[path = "models_convert_tests.rs"]
mod tests;
