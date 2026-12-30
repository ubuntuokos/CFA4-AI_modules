//! A model made of several files (CFA4-NVIDIA-ADAPTIVE-INFERENCE-001 NAI-1, G11): for example a
//! Hugging Face `safetensors` directory with `config.json` and tokenizer files. The manifest names
//! every file with its hash, size and kind; [`ModelManifest::verify`] accepts a directory only when
//! it holds exactly those files, so a runtime that loads the whole directory reads nothing unlisted.
//!
//! Pickle and HDF5 are never part of a manifest: they can run code on load.
//!
//! Layout 2 (CFA4-MODEL-MANAGER-001 15.3/C) allows relative paths (diffusers and transformers
//! folders) and names the role of every file. Layout 1 is still read, and keeps its digest.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::ModelError;
use crate::format::ModelFormat;
use crate::hash::{Sha256Hex, sha256_reader};

/// The manifest layout this code writes. Layout 1 is still read.
pub const MANIFEST_VERSION: u32 = 2;
/// Most files one manifest may list.
pub const MAX_MANIFEST_FILES: usize = 512;
/// Largest manifest text read.
pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
/// Largest layout 1 manifest text read.
const MAX_V1_MANIFEST_BYTES: usize = 256 * 1024;
/// Longest relative path, in bytes.
pub const MAX_PATH_BYTES: usize = 255;
/// Most components of a relative path.
pub const MAX_PATH_DEPTH: usize = 4;
/// Largest shard index file.
pub const MAX_INDEX_BYTES: u64 = 64 * 1024 * 1024;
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

/// Why a file is part of the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileRole {
    Weights,
    /// The index of a sharded model.
    Index,
    Config,
    Tokenizer,
    /// Weights or settings of an adapter.
    Adapter,
    OtherData,
}

impl FileRole {
    /// The role a file name stands for, for a file of this kind.
    pub fn of(path: &str, kind: FileKind) -> Self {
        let base = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
        match kind {
            FileKind::Weights(_) if base.starts_with("adapter_model.") => Self::Adapter,
            FileKind::Weights(_) => Self::Weights,
            FileKind::Data if base.ends_with(".index.json") => Self::Index,
            FileKind::Data if base == "adapter_config.json" => Self::Adapter,
            FileKind::Data if base.ends_with("config.json") || base == "model_index.json" || base == "chat_template.json" || base.ends_with(".jinja") => {
                Self::Config
            }
            FileKind::Data if ["tokenizer", "vocab", "merges", "special_tokens", "added_tokens"].iter().any(|p| base.starts_with(p)) => Self::Tokenizer,
            FileKind::Data => Self::OtherData,
        }
    }

    fn fits(self, kind: FileKind) -> bool {
        match self {
            Self::Adapter => true,
            Self::Weights => matches!(kind, FileKind::Weights(_)),
            _ => kind == FileKind::Data,
        }
    }
}

/// Whether `path` is a safe relative path inside a model folder: `/` separated, at most
/// [`MAX_PATH_DEPTH`] components, none empty or hidden (so no `.` and `..`), no `\` and no control
/// character.
pub fn is_safe_path(path: &str) -> bool {
    path.len() <= MAX_PATH_BYTES
        && path.split('/').count() <= MAX_PATH_DEPTH
        && path.split('/').all(|c| !c.is_empty() && !c.starts_with('.') && !c.chars().any(|c| c.is_control() || c == '\\'))
}

/// One file of the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    /// Relative path with `/` separators; layout 1 has base names only.
    pub file_name: String,
    pub kind: FileKind,
    /// Always set in layout 2, never in layout 1. [`ModelManifest::new`] fills a missing one in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<FileRole>,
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
        if !is_safe_path(n) {
            return Err(invalid("file name", "not a safe relative path"));
        }
        if let Some(role) = self.role {
            if !role.fits(self.kind) {
                return Err(invalid("role", "does not fit the file kind"));
            }
            if role == FileRole::Index && (self.size_bytes > MAX_INDEX_BYTES || extension(n).as_deref() != Some("json")) {
                return Err(invalid("size", "not a shard index within the size bound"));
            }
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
    /// Checks the files and orders them by path. Refuses an empty list, a list without weights,
    /// too many files and paths that differ only in letter case. Writes layout 2.
    pub fn new(mut files: Vec<ManifestFile>) -> Result<Self, ModelError> {
        for f in &mut files {
            f.role.get_or_insert_with(|| FileRole::of(&f.file_name, f.kind));
        }
        Self::checked(MANIFEST_VERSION, files)
    }

    fn checked(version: u32, mut files: Vec<ManifestFile>) -> Result<Self, ModelError> {
        if files.len() > MAX_MANIFEST_FILES {
            return Err(invalid("files", "too many"));
        }
        for f in &files {
            f.validate()?;
        }
        check_names(&files)?;
        if !files.iter().any(|f| matches!(f.kind, FileKind::Weights(_))) {
            return Err(invalid("files", "no weights"));
        }
        files.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        Ok(Self { version, files })
    }

    /// Reads a manifest from JSON, layout 1 or 2.
    pub fn parse(json: &str) -> Result<Self, ModelError> {
        if json.len() > MAX_MANIFEST_BYTES {
            return Err(invalid("manifest", "too large"));
        }
        let raw: Raw = serde_json::from_str(json).map_err(|_| invalid("manifest", "not a model manifest"))?;
        let fits = match raw.version {
            1 => json.len() <= MAX_V1_MANIFEST_BYTES && raw.files.iter().all(|f| f.role.is_none() && !f.file_name.contains('/')),
            MANIFEST_VERSION => raw.files.iter().all(|f| f.role.is_some()),
            _ => return Err(invalid("manifest", "unsupported version")),
        };
        if !fits {
            return Err(invalid("manifest", "does not follow its version"));
        }
        Self::checked(raw.version, raw.files)
    }

    /// The layout of this manifest.
    pub fn version(&self) -> u32 {
        self.version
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
            if let Some(role) = f.role {
                let role = serde_json::to_string(&role).map_err(|e| ModelError::Io(e.to_string()))?;
                h.update(role.as_bytes());
                h.update([0]);
            }
        }
        let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        Sha256Hex::parse(&hex)
    }

    /// Checks that `dir` holds exactly the listed regular files, each with the listed size, hash and
    /// content type, and only the folders those paths need. Symlinks and unlisted entries are
    /// refused.
    ///
    /// The result holds for the moment of the check: the caller keeps the directory in a store area
    /// nothing else writes to.
    pub fn verify(&self, dir: &Path) -> Result<(), ModelError> {
        let folders: BTreeSet<&str> = self.files.iter().flat_map(|f| parents(&f.file_name)).collect();
        let listed: BTreeSet<&str> = self.files.iter().map(|f| f.file_name.as_str()).collect();
        let present = walk(dir, "", &listed, &folders)?;
        if present != self.files.len() {
            return Err(invalid("directory", "missing file"));
        }
        for f in &self.files {
            verify_file(dir, f)?;
        }
        Ok(())
    }
}

/// The folders above `path`: `a` and `a/b` for `a/b/c`.
fn parents(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').filter_map(|(at, _)| path.get(..at))
}

/// No two files, and no two folders, differ only in letter case; no path is both a file and a folder.
fn check_names(files: &[ManifestFile]) -> Result<(), ModelError> {
    let mut folders = BTreeMap::new();
    for folder in files.iter().flat_map(|f| parents(&f.file_name)) {
        if folders.insert(folder.to_lowercase(), folder).is_some_and(|before| before != folder) {
            return Err(invalid("files", "duplicate folder name"));
        }
    }
    let mut seen = BTreeSet::new();
    for f in files {
        let key = f.file_name.to_lowercase();
        if folders.contains_key(&key) || !seen.insert(key) {
            return Err(invalid("files", "duplicate name"));
        }
    }
    Ok(())
}

/// Counts the listed files under `root/prefix`. It descends only into `folders`, so the recursion
/// is as deep as a checked path.
fn walk(root: &Path, prefix: &str, listed: &BTreeSet<&str>, folders: &BTreeSet<&str>) -> Result<usize, ModelError> {
    let io = |e: std::io::Error| ModelError::Io(e.to_string());
    let mut present = 0usize;
    for entry in std::fs::read_dir(root.join(prefix)).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(invalid("directory", "unlisted entry"));
        };
        let path = if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") };
        let kind = entry.file_type().map_err(io)?;
        if listed.contains(path.as_str()) {
            if !kind.is_file() {
                return Err(invalid("directory", "not a regular file"));
            }
            present = present.saturating_add(1);
        } else if folders.contains(path.as_str()) && kind.is_dir() {
            present = present.saturating_add(walk(root, &path, listed, folders)?);
        } else {
            return Err(invalid("directory", "unlisted entry"));
        }
    }
    Ok(present)
}

/// Opens `relative` below `root`, following no symlink in any of its components.
pub(crate) fn open_below(root: &Path, relative: &str) -> std::io::Result<std::fs::File> {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut folder = rustix::fs::open(root, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
    let (parents, name) = relative.rsplit_once('/').unwrap_or(("", relative));
    for part in parents.split('/').filter(|p| !p.is_empty()) {
        folder = rustix::fs::openat(&folder, part, flags | OFlags::DIRECTORY, Mode::empty())?;
    }
    // NONBLOCK keeps a FIFO from hanging.
    Ok(std::fs::File::from(rustix::fs::openat(&folder, name, flags | OFlags::NONBLOCK, Mode::empty())?))
}

fn verify_file(root: &Path, want: &ManifestFile) -> Result<(), ModelError> {
    let io = |e: std::io::Error| ModelError::Io(e.to_string());
    // A symlink swapped in after the directory listing is refused here.
    let mut file = open_below(root, &want.file_name).map_err(io)?;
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
