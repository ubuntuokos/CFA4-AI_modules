//! A model folder becomes an installed package (CFA4-MODEL-MANAGER-001 15.3/E, ST-4): preview,
//! copy into staging, check every file and the shard index, and only then move the files into the
//! store. Anything short of that leaves the store as it was. The user's folder is only read.
//!
//! One package is all or nothing: a cancel, a full disk or a changed file drops the staged folder.
//! Files already in the store (same hash) are kept once.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ModelError;
use crate::format::ModelFormat;
use crate::gguf::{self, Verdict};
use crate::hash::{Sha256Hex, sha256_reader};
use crate::import::{Finding, ScanOverride};
use crate::location::StoreLocation;
use crate::manifest::{FileKind, FileRole, MAX_PATH_DEPTH, ManifestFile, ModelManifest, open_below};
use crate::record::{MAX_ARTIFACTS, ModelId};
use crate::safetensors::{self, Limits};
use crate::shards::{self, Shard};
use crate::support::{self, Disposition, LeftOut};
use crate::view;

/// Most entries (files and folders) a model folder may hold, so a walk always ends soon.
pub const MAX_FOLDER_ENTRIES: usize = 4096;
/// Largest inspection summary kept for one file.
const MAX_INSPECTION_BYTES: usize = 60 * 1024;
const CHUNK: usize = 1 << 20;

/// One file that would go into the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFile {
    /// Relative path with `/` separators.
    pub path: String,
    pub kind: FileKind,
    pub role: FileRole,
    pub size_bytes: u64,
}

/// One entry that stays out, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub path: String,
    pub reason: LeftOut,
}

/// What an import of the folder would do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    pub files: Vec<SourceFile>,
    pub skipped: Vec<Skipped>,
    pub total_bytes: u64,
    /// The only weights are pickle weights: they must be converted first.
    pub needs_conversion: bool,
}

impl Preview {
    /// Whether there are weights CFA4 can check, so an import can start.
    pub fn has_weights(&self) -> bool {
        self.files.iter().any(|f| matches!(f.kind, FileKind::Weights(_)))
    }
}

fn io(e: impl std::fmt::Display) -> ModelError {
    ModelError::Io(e.to_string())
}

fn invalid(reason: &'static str) -> ModelError {
    ModelError::Invalid { field: "model folder", reason }
}

/// Lists a model folder. A symlink or a special file refuses the whole folder; hidden entries, code,
/// archives, pickle weights, empty files and unknown types are listed as left out.
pub fn preview(root: &Path) -> Result<Preview, ModelError> {
    if !fs::metadata(root).map_err(io)?.is_dir() {
        return Err(invalid("not a folder"));
    }
    let mut preview = Preview::default();
    let mut entries = 0usize;
    let mut folders = vec![(String::new(), 0usize)];
    while let Some((prefix, depth)) = folders.pop() {
        for entry in fs::read_dir(root.join(&prefix)).map_err(io)? {
            let entry = entry.map_err(io)?;
            entries = entries.saturating_add(1);
            if entries > MAX_FOLDER_ENTRIES {
                return Err(invalid("too many entries"));
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { return Err(invalid("a name is not readable text")) };
            let path = if prefix.is_empty() { name.to_owned() } else { format!("{prefix}/{name}") };
            let kind = entry.file_type().map_err(io)?;
            if name.starts_with('.') {
                preview.skipped.push(Skipped { path, reason: LeftOut::Unknown });
            } else if kind.is_dir() {
                if depth.saturating_add(1) < MAX_PATH_DEPTH {
                    folders.push((path, depth.saturating_add(1)));
                } else {
                    preview.skipped.push(Skipped { path, reason: LeftOut::Unknown });
                }
            } else if !kind.is_file() {
                return Err(invalid("it holds a symlink or a special file"));
            } else {
                let size = entry.metadata().map_err(io)?.len();
                match support::classify(&path) {
                    Disposition::Include(kind, role) if size > 0 => {
                        preview.total_bytes = preview.total_bytes.saturating_add(size);
                        preview.files.push(SourceFile { path, kind, role, size_bytes: size });
                    }
                    Disposition::Include(..) => preview.skipped.push(Skipped { path, reason: LeftOut::Unknown }),
                    Disposition::LeftOut(reason) => preview.skipped.push(Skipped { path, reason }),
                }
            }
        }
    }
    if preview.files.len() > MAX_ARTIFACTS {
        return Err(invalid("too many model files"));
    }
    preview.files.sort_by(|a, b| a.path.cmp(&b.path));
    preview.skipped.sort_by(|a, b| a.path.cmp(&b.path));
    preview.needs_conversion = !preview.has_weights() && preview.skipped.iter().any(|s| s.reason == LeftOut::PickleWeights);
    Ok(preview)
}

/// A package in the store's staging area. Dropping it removes what was not moved on.
#[derive(Debug)]
pub struct Staged {
    dir: PathBuf,
    manifest: ModelManifest,
}

impl Staged {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn manifest(&self) -> &ModelManifest {
        &self.manifest
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The staging folder while it is filled, before there is a manifest.
struct Partial(Option<PathBuf>);

impl Drop for Partial {
    fn drop(&mut self) {
        if let Some(dir) = &self.0 {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// Copies one file, sharing the blocks where the file system can (reflink), and returns its hash.
/// The hash is of the staged copy, so it is what gets installed.
fn copy(from: &mut fs::File, to: &Path, size: u64, done: &mut u64, progress: &mut dyn FnMut(u64) -> bool) -> Result<Sha256Hex, ModelError> {
    let mut out = fs::OpenOptions::new().read(true).write(true).create_new(true).open(to).map_err(io)?;
    if rustix::fs::ioctl_ficlone(&out, &*from).is_err() {
        let mut buf = vec![0_u8; CHUNK];
        let mut written = 0_u64;
        loop {
            if !progress(done.saturating_add(written)) {
                return Err(invalid("cancelled"));
            }
            let n = from.read(&mut buf).map_err(io)?;
            if n == 0 {
                break;
            }
            written = written.saturating_add(n as u64);
            if written > size {
                return Err(invalid("a file changed while it was copied"));
            }
            out.write_all(buf.get(..n).unwrap_or_default()).map_err(io)?;
        }
    }
    out.sync_all().map_err(io)?;
    drop(out);
    let (hash, copied) = sha256_reader(fs::File::open(to).map_err(io)?)?;
    if copied != size {
        return Err(invalid("a file changed while it was copied"));
    }
    *done = done.saturating_add(size);
    if !progress(*done) {
        return Err(invalid("cancelled"));
    }
    Ok(hash)
}

/// Copies the previewed files into a new folder `name` of the staging area. `progress` gets the
/// bytes done and cancels by returning `false`.
pub fn stage(root: &Path, preview: &Preview, store: &StoreLocation, name: &str, progress: &mut dyn FnMut(u64) -> bool) -> Result<Staged, ModelError> {
    if !preview.has_weights() {
        return Err(invalid(if preview.needs_conversion { "the weights must be converted first" } else { "no weights" }));
    }
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
        return Err(invalid("not a staging name"));
    }
    let dir = store.staging_dir().join(name);
    fs::create_dir(&dir).map_err(io)?;
    let mut partial = Partial(Some(dir.clone()));
    let mut done = 0_u64;
    let mut files = Vec::with_capacity(preview.files.len());
    for f in &preview.files {
        // Follows no symlink, so nothing outside the folder is read.
        let mut from = open_below(root, &f.path).map_err(io)?;
        let meta = from.metadata().map_err(io)?;
        if !meta.is_file() || meta.len() != f.size_bytes {
            return Err(invalid("a file changed since the preview"));
        }
        let to = dir.join(&f.path);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(io)?;
        }
        let sha256 = copy(&mut from, &to, f.size_bytes, &mut done, progress)?;
        files.push(ManifestFile { file_name: f.path.clone(), kind: f.kind, role: Some(f.role), sha256, size_bytes: f.size_bytes });
    }
    let manifest = ModelManifest::new(files)?;
    partial.0 = None;
    Ok(Staged { dir, manifest })
}

/// Puts downloaded files (staged under their planned names) into one package folder `name` of the
/// staging area, at their relative paths. A file the store already holds is linked from there.
/// Every file is hashed again, so a wrong or missing one refuses the package.
pub fn assemble(manifest: ModelManifest, staged: &BTreeMap<Sha256Hex, PathBuf>, store: &StoreLocation, name: &str) -> Result<Staged, ModelError> {
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
        return Err(invalid("not a staging name"));
    }
    let dir = store.staging_dir().join(name);
    fs::create_dir(&dir).map_err(io)?;
    let package = Staged { dir, manifest };
    for f in package.manifest.files() {
        let to = package.dir.join(&f.file_name);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(io)?;
        }
        let stored = store.store_path(&f.sha256);
        let from = if stored.is_file() { &stored } else { staged.get(&f.sha256).ok_or_else(|| invalid("a file is missing"))? };
        // A hard link keeps the download for a retry and takes no space; all of it is in the store.
        fs::hard_link(from, &to).map_err(io)?;
        let (sha256, size) = sha256_reader(fs::File::open(&to).map_err(io)?)?;
        if sha256 != f.sha256 || size != f.size_bytes {
            return Err(ModelError::HashMismatch(f.file_name.clone()));
        }
    }
    Ok(package)
}

/// A finding and the file it is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileFinding {
    pub path: String,
    pub finding: Finding,
}

/// The verdict on a whole package: the worst one of its files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageReport {
    pub verdict: Verdict,
    pub findings: Vec<FileFinding>,
    /// What the inspection of a weights file read, by path.
    pub inspections: BTreeMap<String, Value>,
    /// The position of each shard of a sharded model, from 0, by path.
    pub shard_numbers: BTreeMap<String, u32>,
}

impl PackageReport {
    fn add(&mut self, path: &str, verdict: Verdict, findings: Vec<Finding>) {
        self.verdict = self.verdict.max(verdict);
        self.findings.extend(findings.into_iter().map(|finding| FileFinding { path: path.to_owned(), finding }));
    }

    fn refuse(&mut self, path: &str, id: &str, description: &str) {
        let finding = Finding { id: id.to_owned(), severity: Verdict::Error.severity(), description: description.to_owned() };
        self.add(path, Verdict::Error, vec![finding]);
    }

    fn keep(&mut self, path: &str, report: &impl Serialize) {
        let Ok(mut value) = serde_json::to_value(report) else { return };
        if value.to_string().len() > MAX_INSPECTION_BYTES
            && let Some(object) = value.as_object_mut()
        {
            object.remove("metadata");
            object.remove("findings");
        }
        if value.to_string().len() <= MAX_INSPECTION_BYTES {
            self.inspections.insert(path.to_owned(), value);
        }
    }
}

/// Checks every file of a staged package: its real format, its structure, the data files and the
/// shard index against the shard headers. Nothing from the package is executed.
pub fn check(dir: &Path, manifest: &ModelManifest) -> Result<PackageReport, ModelError> {
    let mut report = PackageReport { verdict: Verdict::Clean, findings: Vec::new(), inspections: BTreeMap::new(), shard_numbers: BTreeMap::new() };
    let mut shards = BTreeMap::new();
    for f in manifest.files() {
        let path = dir.join(&f.file_name);
        let mut head = Vec::new();
        fs::File::open(&path).map_err(io)?.take(64).read_to_end(&mut head).map_err(io)?;
        let found = ModelFormat::detect(&head, path.extension().and_then(|e| e.to_str()));
        match f.kind {
            // A broken safetensors header is not detected as one; its inspection says what is wrong.
            FileKind::Weights(ModelFormat::Safetensors) if matches!(found, ModelFormat::Safetensors | ModelFormat::Unknown) => {
                let (inspection, tensors) = safetensors::inspect_tensors(fs::File::open(&path).map_err(io)?, f.size_bytes, Limits::default())?;
                report.add(&f.file_name, inspection.verdict, inspection.findings.clone());
                report.keep(&f.file_name, &inspection);
                shards.insert(f.file_name.clone(), Shard { tensors: tensors.into_iter().collect(), data_bytes: inspection.data_bytes });
            }
            FileKind::Weights(format) if found != format => {
                report.refuse(&f.file_name, "package-format", "the content is another format than the name says");
            }
            FileKind::Weights(ModelFormat::Gguf) => {
                let inspection = gguf::inspect(&path)?;
                report.add(&f.file_name, inspection.verdict, inspection.findings.clone());
                report.keep(&f.file_name, &inspection);
            }
            FileKind::Weights(_) => {}
            FileKind::Data if found.scan_required() => {
                report.refuse(&f.file_name, "package-hidden-pickle", "a data file holds pickle or HDF5 content");
            }
            FileKind::Data => {
                let role = f.role.unwrap_or(FileRole::OtherData);
                let inspection = support::inspect(&f.file_name, role, fs::File::open(&path).map_err(io)?);
                report.add(&f.file_name, inspection.verdict, inspection.findings);
            }
        }
    }
    for f in manifest.files().iter().filter(|f| f.role == Some(FileRole::Index)) {
        let bytes = fs::read(dir.join(&f.file_name)).map_err(io)?;
        let index = shards::check_index(&f.file_name, &bytes, &shards);
        report.add(&f.file_name, index.verdict, index.findings);
    }
    if manifest.files().iter().any(|f| f.role == Some(FileRole::Index)) {
        for (n, path) in (0u32..).zip(shards.keys()) {
            report.shard_numbers.insert(path.clone(), n);
        }
    }
    Ok(report)
}

/// How a staged package ended.
#[derive(Debug)]
pub enum PackageOutcome {
    /// Every file is in the store.
    Installed,
    /// The whole package is in quarantine at this path.
    Quarantined(PathBuf),
}

/// Moves a checked package on. It is installed when the verdict is `clean`, or `suspicious` and the
/// user approved these findings of this package (`overrides`, matched on the manifest digest).
/// Everything else goes to quarantine as a whole.
pub fn finish(
    store: &StoreLocation,
    staged: &Staged,
    report: &PackageReport,
    model: &ModelId,
    overrides: &[ScanOverride],
) -> Result<PackageOutcome, ModelError> {
    let digest = staged.manifest.digest()?;
    let approved = report.verdict == Verdict::Suspicious
        && overrides.iter().any(|o| &o.model == model && o.sha256 == digest && report.findings.iter().all(|f| o.finding_ids.contains(&f.finding.id)));
    if report.verdict != Verdict::Clean && !approved {
        let to = store.quarantine_dir().join(digest.as_str());
        if !to.exists() {
            fs::rename(&staged.dir, &to).map_err(io)?;
        }
        return Ok(PackageOutcome::Quarantined(to));
    }
    // checked before anything moves: without hard links there is no view for a runner
    if staged.manifest.files().len() > 1 && !view::can_link(store) {
        return Err(view::no_links());
    }
    for f in staged.manifest.files() {
        let to = store.store_path(&f.sha256);
        if to.exists() {
            continue;
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(io)?;
        }
        // Hashed when it was staged; nothing else writes into the staging folder.
        fs::rename(staged.dir.join(&f.file_name), &to).map_err(io)?;
    }
    view::write_package(store, &staged.manifest)?;
    view::build_view(store, &digest)?;
    Ok(PackageOutcome::Installed)
}

#[cfg(test)]
#[path = "package_tests.rs"]
mod tests;
