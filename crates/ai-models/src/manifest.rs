//! A model made of several files (CFA4-NVIDIA-ADAPTIVE-INFERENCE-001 NAI-1, G11): for example a
//! Hugging Face `safetensors` directory with `config.json` and tokenizer files. The manifest names
//! every file with its hash, size and kind; [`ModelManifest::verify`] accepts a directory only when
//! it holds exactly those files, so a runtime that loads the whole directory reads nothing unlisted.
//!
//! Pickle and HDF5 are never part of a manifest: they can run code on load.

use std::collections::BTreeSet;
use std::io::{Read, Seek};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::ModelError;
use crate::format::ModelFormat;
use crate::hash::{Sha256Hex, sha256_reader};

/// The manifest layout this code reads and writes.
pub const MANIFEST_VERSION: u32 = 1;
/// Most files one manifest may list.
pub const MAX_MANIFEST_FILES: usize = 512;
/// Largest manifest text read.
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
/// Largest auxiliary (non-weight) file.
pub const MAX_DATA_BYTES: u64 = 256 * 1024 * 1024;

/// Extensions an auxiliary file may have: configuration, vocabulary, tokenizer, notes.
const DATA_EXTENSIONS: [&str; 5] = ["json", "txt", "model", "jinja", "md"];

/// What one file of the model is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    /// Weights in a format CFA4 can check structurally (never pickle or HDF5).
    Weights(ModelFormat),
    /// Configuration or tokenizer data, read but never executed.
    Data,
}

/// One file of the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    /// Base name only: a manifest has no subdirectories.
    pub file_name: String,
    pub kind: FileKind,
    pub sha256: Sha256Hex,
    pub size_bytes: u64,
}

/// The files of one model. Built by [`ModelManifest::new`] or [`ModelManifest::parse`], both of
/// which check it, so a value always holds a valid list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelManifest {
    version: u32,
    files: Vec<ManifestFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    version: u32,
    files: Vec<ManifestFile>,
}

fn invalid(field: &'static str, reason: &'static str) -> ModelError {
    ModelError::Invalid { field, reason }
}

fn extension(name: &str) -> Option<String> {
    Path::new(name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase)
}

impl ManifestFile {
    fn validate(&self) -> Result<(), ModelError> {
        let n = &self.file_name;
        if n.is_empty() || n.len() > 255 || n.starts_with('.') || n.chars().any(|c| c.is_control() || c == '/' || c == '\\') {
            return Err(invalid("file name", "not a plain base name"));
        }
        if self.size_bytes == 0 {
            return Err(invalid("size", "zero"));
        }
        match self.kind {
            FileKind::Weights(f) if !f.structural_check() => Err(invalid("format", "weights format not allowed in a manifest")),
            FileKind::Weights(_) => Ok(()),
            FileKind::Data if !extension(n).is_some_and(|e| DATA_EXTENSIONS.contains(&e.as_str())) => Err(invalid("file name", "data file type not allowed")),
            FileKind::Data if self.size_bytes > MAX_DATA_BYTES => Err(invalid("size", "data file too large")),
            FileKind::Data => Ok(()),
        }
    }
}

impl ModelManifest {
    /// Checks the files and orders them by name. Refuses an empty list, a list without weights, too
    /// many files and names that differ only in letter case.
    pub fn new(mut files: Vec<ManifestFile>) -> Result<Self, ModelError> {
        if files.len() > MAX_MANIFEST_FILES {
            return Err(invalid("files", "too many"));
        }
        let mut seen = BTreeSet::new();
        for f in &files {
            f.validate()?;
            if !seen.insert(f.file_name.to_lowercase()) {
                return Err(invalid("files", "duplicate name"));
            }
        }
        if !files.iter().any(|f| matches!(f.kind, FileKind::Weights(_))) {
            return Err(invalid("files", "no weights"));
        }
        files.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        Ok(Self { version: MANIFEST_VERSION, files })
    }

    /// Reads a manifest from JSON.
    pub fn parse(json: &str) -> Result<Self, ModelError> {
        if json.len() > MAX_MANIFEST_BYTES {
            return Err(invalid("manifest", "too large"));
        }
        let raw: Raw = serde_json::from_str(json).map_err(|_| invalid("manifest", "not a model manifest"))?;
        if raw.version != MANIFEST_VERSION {
            return Err(invalid("manifest", "unsupported version"));
        }
        Self::new(raw.files)
    }

    /// The files, ordered by name.
    pub fn files(&self) -> &[ManifestFile] {
        &self.files
    }

    /// One hash for the whole model: it changes when any name, kind, hash or size changes. Use it
    /// where a single-file model uses the file's hash.
    pub fn digest(&self) -> Result<Sha256Hex, ModelError> {
        let mut h = Sha256::new();
        h.update(b"cfa4-model-manifest\0");
        h.update(self.version.to_le_bytes());
        for f in &self.files {
            let kind = serde_json::to_string(&f.kind).map_err(|e| ModelError::Io(e.to_string()))?;
            for part in [f.file_name.as_str(), kind.as_str(), f.sha256.as_str()] {
                h.update(part.as_bytes());
                h.update([0]);
            }
            h.update(f.size_bytes.to_le_bytes());
        }
        let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        Sha256Hex::parse(&hex)
    }

    /// Checks that `dir` holds exactly the listed regular files, each with the listed size, hash and
    /// content type. Symlinks, subdirectories and unlisted files are refused.
    ///
    /// The result holds for the moment of the check: the caller keeps the directory in a store area
    /// nothing else writes to.
    pub fn verify(&self, dir: &Path) -> Result<(), ModelError> {
        let io = |e: std::io::Error| ModelError::Io(e.to_string());
        let mut present = 0usize;
        for entry in std::fs::read_dir(dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let name = entry.file_name();
            let listed = name.to_str().is_some_and(|n| self.files.iter().any(|f| f.file_name == n));
            if !listed {
                return Err(invalid("directory", "unlisted entry"));
            }
            if !entry.file_type().map_err(io)?.is_file() {
                return Err(invalid("directory", "not a regular file"));
            }
            present = present.saturating_add(1);
        }
        if present != self.files.len() {
            return Err(invalid("directory", "missing file"));
        }
        for f in &self.files {
            verify_file(&dir.join(&f.file_name), f)?;
        }
        Ok(())
    }
}

fn verify_file(path: &Path, want: &ManifestFile) -> Result<(), ModelError> {
    use rustix::fs::{Mode, OFlags};
    let io = |e: std::io::Error| ModelError::Io(e.to_string());
    // NOFOLLOW refuses a symlink swapped in after the directory listing; NONBLOCK keeps a FIFO from hanging.
    let fd = rustix::fs::open(path, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty()).map_err(|e| io(e.into()))?;
    let mut file = std::fs::File::from(fd);
    let meta = file.metadata().map_err(io)?;
    if !meta.is_file() || meta.len() != want.size_bytes {
        return Err(ModelError::HashMismatch(want.file_name.clone()));
    }
    let mut header = [0u8; 16];
    let mut got = 0;
    while let Some(rest) = header.get_mut(got..).filter(|r| !r.is_empty()) {
        match file.read(rest).map_err(io)? {
            0 => break,
            n => got += n,
        }
    }
    let found = ModelFormat::detect(header.get(..got).unwrap_or_default(), extension(&want.file_name).as_deref());
    let content_ok = match want.kind {
        FileKind::Weights(format) => found == format,
        FileKind::Data => !found.scan_required(),
    };
    if !content_ok {
        return Err(invalid("format", "content does not match the manifest"));
    }
    file.rewind().map_err(io)?;
    let (hash, size) = sha256_reader(file.take(want.size_bytes.saturating_add(1)))?;
    if hash != want.sha256 || size != want.size_bytes {
        return Err(ModelError::HashMismatch(want.file_name.clone()));
    }
    Ok(())
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;
