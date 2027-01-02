//! Pickle → safetensors conversion (CFA4-MODEL-MANAGER-001 15.3/F, ST-6). The converter is a
//! Python program in the user's pinned PyTorch environment (`workers/pytorch`), started only
//! through `cfa4-convert-launch` (no network, no program start, the source read-only). CFA4 does
//! not take its word: the output goes through the safetensors inspector, and every tensor's name,
//! dtype, shape and bytes are compared here with what was read from the source.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ::safetensors::tensor::Metadata;
use serde::{Deserialize, Serialize};

use crate::error::ModelError;
use crate::gguf::Verdict;
use crate::hash::{Sha256Hex, sha256_file, sha256_reader};
use crate::safetensors::{self, Limits};

const SCRIPT: &str = include_str!("../../../workers/pytorch/cfa4_pytorch_worker/convert.py");
/// Largest report read from the converter (131 072 tensors fit).
const MAX_REPORT: u64 = 64 * 1024 * 1024;
const OUTPUT: &str = "model.safetensors";
/// How much of the converter's error output is kept for the message of a run without a report.
const MAX_STDERR_TAIL: usize = 2000;

#[derive(Debug, Deserialize)]
struct Read1 {
    name: String,
    dtype: String,
    shape: Vec<u64>,
    sha256: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Report {
    ok: bool,
    error: String,
    torch: String,
    tensors: Vec<Read1>,
    shared: Vec<String>,
    dropped: Vec<String>,
}

/// A checked conversion result, still in the work folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Converted {
    pub output: PathBuf,
    pub source_sha256: Sha256Hex,
    pub sha256: Sha256Hex,
    pub size_bytes: u64,
    pub tensors: u64,
    /// Tensors that shared memory in the source and were written separately.
    pub shared: Vec<String>,
    /// Entries of the source that are not tensors and are not in the output.
    pub dropped: Vec<String>,
    /// The version of the library that read the source.
    pub torch: String,
}

#[derive(Debug, Clone)]
pub struct Converter {
    /// `cfa4-convert-launch`.
    pub launcher: PathBuf,
    /// The interpreter of the pinned environment (`<venv>/bin/python`).
    pub python: PathBuf,
    pub timeout: Duration,
}

fn io(e: impl std::fmt::Display) -> ModelError {
    ModelError::Io(e.to_string())
}

fn refused(why: impl std::fmt::Display) -> ModelError {
    ModelError::Io(format!("not converted: {why}"))
}

impl Converter {
    /// Converts `source` into `work`, a new empty private folder. On any error the folder holds
    /// nothing to use and the caller removes it. The source is only read.
    pub fn convert(&self, source: &Path, work: &Path) -> Result<Converted, ModelError> {
        let (source_sha256, _) = sha256_file(source)?;
        let script = work.join("convert.py");
        fs::write(&script, SCRIPT).map_err(io)?;
        let output = work.join(OUTPUT);
        let report = self.run(&script, source, &output, work)?;
        if !report.ok {
            return Err(refused(report.error));
        }
        compare(&output, &report)?;
        if sha256_file(source)?.0 != source_sha256 {
            return Err(refused("the source file changed during the conversion"));
        }
        let (sha256, size_bytes) = sha256_file(&output)?;
        Ok(Converted {
            output,
            source_sha256,
            sha256,
            size_bytes,
            tensors: report.tensors.len() as u64,
            shared: report.shared,
            dropped: report.dropped,
            torch: report.torch,
        })
    }

    fn run(&self, script: &Path, source: &Path, output: &Path, work: &Path) -> Result<Report, ModelError> {
        let venv = self.python.parent().and_then(Path::parent).ok_or_else(|| refused("the interpreter path is not `<venv>/bin/python`"))?;
        let mut command = Command::new(&self.launcher);
        command.arg("--read").arg(venv).arg("--read").arg(source).arg("--work").arg(work).arg("--");
        command.arg(&self.python).arg("-I").arg(script).arg(source).arg(output);
        command.env_clear().env("PATH", "/usr/bin:/bin").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|e| refused(format!("cannot start the converter: {e}")))?;
        let Some(out) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(refused("no converter output"));
        };
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = out.take(MAX_REPORT).read_to_string(&mut text);
            text
        });
        // drained while the child runs, so a chatty library cannot block it
        let errors = child.stderr.take().map(|err| std::thread::spawn(move || tail(err)));
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() < self.timeout => std::thread::sleep(Duration::from_millis(20)),
                done => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(refused(match done {
                        Ok(_) => "the converter timed out".to_owned(),
                        Err(e) => e.to_string(),
                    }));
                }
            }
        };
        let text = reader.join().unwrap_or_default();
        let last = text.lines().next_back().unwrap_or("");
        serde_json::from_str(last).map_err(|_| {
            let said = errors.and_then(|t| t.join().ok()).unwrap_or_default();
            refused(format!("the converter gave no report ({status}): {}", said.trim()))
        })
    }
}

/// The last [`MAX_STDERR_TAIL`] bytes of `from`, read to its end.
fn tail(mut from: impl Read) -> String {
    let mut kept = Vec::new();
    let mut chunk = [0_u8; 4096];
    while let Ok(n) = from.read(&mut chunk) {
        if n == 0 {
            break;
        }
        kept.extend_from_slice(chunk.get(..n).unwrap_or_default());
        kept.drain(..kept.len().saturating_sub(MAX_STDERR_TAIL));
    }
    String::from_utf8_lossy(&kept).into_owned()
}

/// Checks the written file against what the converter read.
fn compare(output: &Path, report: &Report) -> Result<(), ModelError> {
    // a link put in the output's place would be read as something else
    let meta = fs::symlink_metadata(output).map_err(|_| refused("no output"))?;
    if !meta.is_file() {
        return Err(refused("the output is not a file"));
    }
    let mut file = File::open(output).map_err(io)?;
    let (inspected, names) = safetensors::inspect_tensors(&file, meta.len(), Limits::default())?;
    if inspected.verdict != Verdict::Clean {
        return Err(refused("the output did not pass the safetensors check"));
    }
    let mut read = BTreeMap::new();
    for t in &report.tensors {
        if read.insert(t.name.as_str(), t).is_some() {
            return Err(refused("a tensor is reported twice"));
        }
    }
    if names.iter().map(String::as_str).collect::<BTreeSet<_>>() != read.keys().copied().collect() {
        return Err(refused("the output does not hold the source's tensors"));
    }
    let header_len = inspected.header_bytes;
    let mut header = Vec::new();
    file.seek(SeekFrom::Start(8)).map_err(io)?;
    (&file).take(header_len).read_to_end(&mut header).map_err(io)?;
    let metadata: Metadata = serde_json::from_slice(&header).map_err(refused)?;
    let data_start = header_len.saturating_add(8);
    for (name, want) in read {
        let info = metadata.info(name).ok_or_else(|| refused(format!("tensor {name} is missing")))?;
        let shape: Vec<u64> = info.shape.iter().map(|&n| n as u64).collect();
        if info.dtype.to_string() != want.dtype || shape != want.shape {
            return Err(refused(format!("tensor {name} has another dtype or shape")));
        }
        let (from, to) = info.data_offsets;
        file.seek(SeekFrom::Start(data_start.saturating_add(from as u64))).map_err(io)?;
        let (hash, size) = sha256_reader((&file).take(to.saturating_sub(from) as u64))?;
        if size != to.saturating_sub(from) as u64 || hash.as_str() != want.sha256 {
            return Err(refused(format!("tensor {name} has other values")));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;
