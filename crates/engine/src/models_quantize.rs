//! `models.quantize` (CFA4-AGENTIC-INTELLIGENCE-001 E11, 7.4): a GGUF model file becomes a
//! smaller one with the user's own `llama-quantize`, run confined by the LLM worker. The result is
//! a new file the user names; the input is never changed and nothing is installed: the new file is
//! imported like any other model (`models.import`). The record of the run is the job's result.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use cfa4_llm_worker::quantize::{Recipe, Request, TYPES, quantize};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::{Result, Session};

const C: &str = "models.quantize";
/// Where the package installs the worker.
const LLM_WORKER: &str = "/usr/lib/cfa4/ai/cfa4-llm-worker";
/// A large model takes long; a hang still ends.
const TIMEOUT: Duration = Duration::from_secs(6 * 3600);

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

fn default_threads() -> u32 {
    std::thread::available_parallelism().map(|n| u32::try_from(n.get()).unwrap_or(1)).unwrap_or(1).min(1024)
}

/// The request from the command's parameters and the two programs of this computer.
fn request(p: &Value, tool: PathBuf, launcher: PathBuf) -> Result<Request> {
    let path = |name: &str| str_p(p, name).map(PathBuf::from).filter(|x| x.is_absolute()).ok_or_else(|| bad(C, format!("`{name}` must be an absolute path")));
    let input = path("path")?;
    // `metadata`: opening a pipe or a device could block or never end.
    if !std::fs::metadata(&input).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Err(bad(C, "`path` must be a model file"));
    }
    let output = path("output")?;
    if output.extension().and_then(|e| e.to_str()) != Some("gguf") {
        return Err(bad(C, "`output` must end in .gguf"));
    }
    if output.symlink_metadata().is_ok() {
        return Err(bad(C, "`output` exists already"));
    }
    if !output.parent().is_some_and(Path::is_dir) {
        return Err(bad(C, "the folder of `output` does not exist"));
    }
    let target = str_p(p, "target").unwrap_or("").to_owned();
    if !TYPES.contains(&target.as_str()) {
        return Err(bad(C, format!("`target` must be one of {}", TYPES.join(", "))));
    }
    let threads = match p.get("threads") {
        None | Some(Value::Null) => default_threads(),
        Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| (1..=1024).contains(n)).ok_or_else(|| bad(C, "`threads` must be 1..=1024"))?,
    };
    let imatrix = match str_p(p, "imatrix") {
        Some(_) => Some(path("imatrix")?),
        None => None,
    };
    Ok(Request { tool, launcher: Some(launcher), input, output, recipe: Recipe { target, threads, imatrix }, timeout: TIMEOUT })
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let tool = env_path("CFA4_LLAMA_QUANTIZE")
        .filter(|t| t.is_file())
        .ok_or_else(|| bad(C, "set CFA4_LLAMA_QUANTIZE to the llama-quantize program of your llama.cpp"))?;
    let launcher = env_path("CFA4_LLM_WORKER").unwrap_or_else(|| PathBuf::from(LLM_WORKER));
    if !launcher.is_file() {
        return Err(bad(C, "`cfa4-llm-worker` is not installed"));
    }
    let request = request(p, tool, launcher)?;
    let name = request.input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let wait = p.get("wait").and_then(Value::as_bool) == Some(true);
    crate::models_import::start_job(s, C, format!("Quantize model {name}"), wait, move |progress| {
        let cancelled = || progress.is_some_and(|p| p.cancel.load(Ordering::Relaxed));
        let record = quantize(&request, &cancelled).map_err(|e| e.to_string())?;
        Ok(json!({"output": request.output.to_string_lossy(), "record": record}))
    })
}

pub fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: C,
        label: "Quantize GGUF Model",
        menu: &[],
        shortcut: None,
        params: r#"{"path":path,"output":path,"target":string,"threads":int?,"imatrix":path?,"wait":bool=false}"#,
        enabled: always,
        run,
        journal: false,
    }]
}

#[cfg(test)]
#[path = "models_quantize_tests.rs"]
mod tests;
