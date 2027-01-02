//! Tensors as files (CFA4-SPATIAL-MOTION-INTELLIGENCE-001 K-9): an image tensor does not fit in one
//! protocol line, so the line names a file of little-endian `f32` values and its SHA-256. The file has
//! no header; the shape travels in the message.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use cfa4_ai_workers::FailureKind;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{RunError, err, hex, is_sha256};

/// An input tensor kept as a file.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TensorFile {
    path: String,
    sha256: String,
}

impl TensorFile {
    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// Reads a whole file of at most `max` bytes (the weights of an IR model) and checks its SHA-256.
#[cfg(feature = "openvino")]
pub(crate) fn read_bytes(file: &TensorFile, max: u64) -> Result<Vec<u8>, RunError> {
    let path = Path::new(&file.path);
    if !is_sha256(&file.sha256) || !path.is_absolute() {
        return Err(refused("weights needs an absolute path and a 64 character lowercase SHA-256"));
    }
    let meta = std::fs::metadata(path).map_err(|e| refused(format!("weights file: {e}")))?;
    if !meta.is_file() || meta.len() > max {
        return Err(refused("the weights file is not a regular file or is too large"));
    }
    let mut bytes = Vec::new();
    let open = std::fs::File::open(path).map_err(|e| refused(format!("weights file: {e}")))?;
    open.take(max.saturating_add(1)).read_to_end(&mut bytes).map_err(|e| refused(format!("weights file: {e}")))?;
    if bytes.len() as u64 > max || hex(&Sha256::digest(&bytes)) != file.sha256 {
        return Err(err(FailureKind::ModelIntegrity, "the weights file does not match its SHA-256"));
    }
    Ok(bytes)
}

fn refused(message: impl Into<String>) -> RunError {
    err(FailureKind::InvalidRequest, message)
}

/// Reads `count` values. The hash is checked on the same bytes that are then used.
pub(crate) fn read(file: &TensorFile, count: usize) -> Result<Vec<f32>, RunError> {
    if !is_sha256(&file.sha256) {
        return Err(refused("dataFile.sha256 must be 64 lowercase hex characters"));
    }
    let path = Path::new(&file.path);
    if !path.is_absolute() {
        return Err(refused("dataFile.path must be absolute"));
    }
    let want = (count as u64).checked_mul(4).ok_or_else(|| refused("data does not fill the shape"))?;
    // before opening: a pipe or a device would block or never end
    let meta = std::fs::metadata(path).map_err(|e| refused(format!("data file: {e}")))?;
    if !meta.is_file() || meta.len() != want {
        return Err(refused("the data file does not fill the shape"));
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(count.saturating_mul(4)).map_err(|_| err(FailureKind::OutOfMemory, "no memory for the data file"))?;
    let open = std::fs::File::open(path).map_err(|e| refused(format!("data file: {e}")))?;
    open.take(want.saturating_add(1)).read_to_end(&mut bytes).map_err(|e| refused(format!("data file: {e}")))?;
    if bytes.len() as u64 != want {
        return Err(refused("the data file changed while it was read"));
    }
    if hex(&Sha256::digest(&bytes)) != file.sha256 {
        return Err(refused("the data file does not match its SHA-256"));
    }
    Ok(bytes.chunks_exact(4).filter_map(|c| c.try_into().ok().map(f32::from_le_bytes)).collect())
}

/// The directory an output goes to, checked before the model runs.
pub(crate) fn output_dir(dir: &str) -> Result<PathBuf, RunError> {
    let path = PathBuf::from(dir);
    if !path.is_absolute() || !path.is_dir() {
        return Err(refused("outputDir must be an existing absolute directory"));
    }
    Ok(path)
}

/// Writes `data` as `<sha256>.f32` in `dir`: a new temporary file first, then a rename, so a reader
/// never sees half a file.
pub(crate) fn write(dir: &Path, data: &[f32]) -> Result<Value, RunError> {
    let failed = |e: std::io::Error| err(FailureKind::WorkerCrash, format!("output file: {e}"));
    let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
    let sha = hex(&Sha256::digest(&bytes));
    let path = dir.join(format!("{sha}.f32"));
    let part = dir.join(format!(".{sha}.{}.part", std::process::id()));
    // `create_new` never follows a link that is already there
    let mut out = std::fs::File::options().write(true).create_new(true).open(&part).map_err(failed)?;
    let written = out.write_all(&bytes).and_then(|()| out.sync_all()).and_then(|()| std::fs::rename(&part, &path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        return Err(failed(e));
    }
    Ok(json!({ "path": path, "sha256": sha, "bytes": bytes.len() }))
}
