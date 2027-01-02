//! The data sheet of an installed model and its tensor list (CFA4-MODEL-MANAGER-001 15.3/J).
//!
//! The data sheet joins what the database keeps (source, the inspection of each file) with the
//! model's files. A safetensors or GGUF file without a stored inspection (a single file) is read from its
//! header now; anything else that was never inspected is "not checked", never clean. The tensor
//! list is read from the headers on demand; tensor data is never read.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;

use cfa4_ai_models::safetensors::{self, Limits, TensorInfo};
use cfa4_ai_models::{Sha256Hex, gguf};
use serde_json::{Value, json};

use crate::commands::{bad, str_p};
use crate::models::{InstalledFile, InstalledModel, ModelDetails, open_store};
use crate::{Result, Session};

const C: &str = "models.tensors";
/// Most tensors one reply holds; `matched` says how many there are.
const MAX_LISTED: usize = 500;
/// Most findings one data sheet holds.
const MAX_FINDINGS: usize = 200;
const MAX_SEARCH_CHARS: usize = 256;

fn is_safetensors(file: &InstalledFile) -> bool {
    file.file_name.to_ascii_lowercase().ends_with(".safetensors")
}

/// The file in the first of the user's own stores that holds it.
fn open_file(s: &Session, file: &InstalledFile) -> Option<(File, u64)> {
    let hash = Sha256Hex::parse(&file.sha256).ok()?;
    file.stores.iter().find_map(|root| {
        let index = s.prefs.model_stores.iter().position(|r| r == root)?;
        let opened = File::open(open_store(s, index, C).ok()?.store_path(&hash)).ok()?;
        let len = opened.metadata().ok()?.len();
        Some((opened, len))
    })
}

/// How bad a verdict is; the order is the engine's.
fn rank(verdict: &str) -> u8 {
    match verdict {
        "clean" => 0,
        "suspicious" => 1,
        "incomplete" => 2,
        "error" => 3,
        _ => 4,
    }
}

/// The data sheet. The counts are `null` unless every weights file was read.
pub(crate) fn card(s: &Session, model: &InstalledModel, details: &ModelDetails) -> Value {
    let (mut tensors, mut parameters) = (0u64, 0u64);
    let mut dtypes: BTreeMap<String, u64> = BTreeMap::new();
    let mut findings = Vec::new();
    let mut worst: Option<String> = None;
    let (mut counted, mut complete) = (false, true);
    let mut files = Vec::new();
    for f in &model.files {
        let stored = details.files.iter().find(|d| d.file_name == f.file_name).and_then(|d| d.inspection.clone());
        let is_gguf = f.file_name.to_ascii_lowercase().ends_with(".gguf");
        let weights = is_gguf || is_safetensors(f);
        let inspection = stored.or_else(|| {
            let (file, len) = weights.then(|| open_file(s, f)).flatten()?;
            if is_gguf {
                serde_json::to_value(gguf::inspect_reader(BufReader::new(file), len).ok()?).ok()
            } else {
                serde_json::to_value(safetensors::inspect_reader(file, len, Limits::default()).ok()?).ok()
            }
        });
        let verdict = inspection.as_ref().and_then(|i| i.get("verdict")).and_then(Value::as_str);
        match verdict {
            Some(v) if worst.as_deref().is_none_or(|w| rank(v) > rank(w)) => worst = Some(v.to_owned()),
            Some(_) => {}
            None => complete &= !weights,
        }
        if let Some(i) = &inspection {
            for x in i.get("findings").and_then(Value::as_array).into_iter().flatten() {
                if findings.len() < MAX_FINDINGS {
                    findings.push(json!({"file": f.file_name, "severity": x.get("severity"), "description": x.get("description")}));
                }
            }
        }
        if weights {
            // safetensors reports `dtypes` with per-type statistics, GGUF `tensor_types` with plain counts.
            let read = inspection.as_ref().and_then(|i| {
                let by_type = i.get("dtypes").or_else(|| i.get("tensor_types"))?.as_object()?;
                Some((i.get("tensor_count")?.as_u64()?, i.get("parameter_count")?.as_u64()?, by_type))
            });
            match read {
                Some((t, p, by_type)) => {
                    counted = true;
                    tensors = tensors.saturating_add(t);
                    parameters = parameters.saturating_add(p);
                    for (name, stat) in by_type {
                        let n = stat.as_u64().or_else(|| stat.get("tensors").and_then(Value::as_u64)).unwrap_or(0);
                        let total = dtypes.entry(name.clone()).or_default();
                        *total = total.saturating_add(n);
                    }
                }
                None => complete = false,
            }
        }
        files.push(json!({"fileName": f.file_name, "sha256": f.sha256, "sizeBytes": f.size_bytes, "verdict": verdict}));
    }
    // A clean part does not make a partly checked model clean.
    let verdict = worst.filter(|v| complete || v != "clean");
    let known = counted && complete;
    json!({
        "sourceUrl": details.source_url,
        "files": files,
        "verdict": verdict,
        "findings": findings,
        "tensorCount": known.then_some(tensors),
        "parameterCount": known.then_some(parameters),
        "dtypes": known.then_some(dtypes),
    })
}

/// `models.tensors`: the tensors of a model's safetensors files whose name holds `search`.
pub(crate) fn tensors(s: &mut Session, p: &Value) -> Result<Value> {
    let key = str_p(p, "key").ok_or_else(|| bad(C, "`key` is required"))?;
    let search = str_p(p, "search").unwrap_or("").trim();
    if search.chars().count() > MAX_SEARCH_CHARS {
        return Err(bad(C, "`search` is too long"));
    }
    let search = search.to_lowercase();
    let journal = s.model_journal.clone().ok_or_else(|| bad(C, "the list of installed models needs the database"))?;
    let models = journal.list().map_err(|e| bad(C, e))?;
    let model = models.iter().find(|m| m.id == key && m.state != "removed").ok_or_else(|| bad(C, "no such model"))?;
    let (mut total, mut matched) = (0usize, 0usize);
    let mut listed = Vec::new();
    let mut unread = Vec::new();
    let mut readable = 0usize;
    for f in model.files.iter().filter(|f| is_safetensors(f)) {
        let read = open_file(s, f).and_then(|(file, len)| safetensors::inspect_listing(file, len, Limits::default()).ok());
        let Some((report, found)) = read.filter(|(r, found)| !found.is_empty() || r.findings.is_empty()) else {
            unread.push(f.file_name.clone());
            continue;
        };
        readable = readable.saturating_add(1);
        total = total.saturating_add(usize::try_from(report.tensor_count).unwrap_or(usize::MAX));
        for TensorInfo { name, dtype, shape } in found {
            if search.is_empty() || name.to_lowercase().contains(&search) {
                matched = matched.saturating_add(1);
                if listed.len() < MAX_LISTED {
                    listed.push(json!({"file": f.file_name, "name": name, "dtype": dtype, "shape": shape}));
                }
            }
        }
    }
    if readable == 0 && unread.is_empty() {
        return Err(bad(C, "the model has no safetensors file"));
    }
    Ok(json!({"key": key, "total": total, "matched": matched, "tensors": listed, "unread": unread}))
}

#[cfg(test)]
#[path = "models_card_tests.rs"]
mod tests;
