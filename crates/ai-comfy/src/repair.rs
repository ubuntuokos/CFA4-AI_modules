//! `ai.comfy.repair`: compares the managed directory with the approved pin and puts back what
//! differs. It downloads nothing. The sources are checked against the hash-verified archive itself,
//! so no stored file list can be forged along with them.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::approval::Approvals;
use crate::config;
use crate::error::{ComfyError, io};
use crate::extract::for_each_file;
use crate::install::{Layout, sha256_file};
use crate::nodes::NodeList;
use crate::pin::Pin;
use crate::state::InstallState;

/// What the install was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub pin: Pin,
    /// The shared model store.
    pub models_dir: PathBuf,
}

const MAX_RECORD: u64 = 64 * 1024;

impl Record {
    pub fn save(&self, layout: &Layout) -> Result<(), ComfyError> {
        let text = serde_json::to_vec_pretty(self).map_err(|e| ComfyError::BadRecord(e.to_string()))?;
        config::write_managed(&layout.record(), &text)
    }

    pub fn load(layout: &Layout) -> Result<Self, ComfyError> {
        let record: Record = serde_json::from_str(&read_small(&layout.record())?).map_err(|e| ComfyError::BadRecord(e.to_string()))?;
        record.pin.validate()?;
        Ok(record)
    }
}

fn read_small(path: &Path) -> Result<String, ComfyError> {
    if fs::metadata(path).map_err(io)?.len() > MAX_RECORD {
        return Err(ComfyError::BadRecord("record too large".into()));
    }
    fs::read_to_string(path).map_err(io)
}

/// What repair did and what it could not do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepairReport {
    /// Files written back.
    pub restored: Vec<String>,
    /// Files that do not belong to the sources, moved aside (never deleted).
    pub quarantined: Vec<String>,
    /// What needs a reinstall with the user's approval.
    pub problems: Vec<String>,
    pub state: InstallState,
}

/// True if the file is a regular file (not a link) with exactly this content.
fn same(path: &Path, content: &[u8]) -> bool {
    let plain = fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == content.len() as u64);
    plain && fs::read(path).is_ok_and(|d| d == content)
}

/// Writes `content` unless the file already has it. A link or directory in the way is moved aside.
fn restore(layout: &Layout, root: &Path, rel: &Path, content: &[u8], report: &mut RepairReport) -> Result<(), ComfyError> {
    let path = root.join(rel);
    if same(&path, content) && parents_are_real(root, rel) {
        return Ok(());
    }
    let mut walk = root.to_path_buf();
    let mut inside = PathBuf::new();
    for part in rel.components() {
        walk.push(part);
        inside.push(part);
        let Ok(meta) = fs::symlink_metadata(&walk) else { break };
        let last = inside == rel;
        if meta.file_type().is_symlink() || (!last && !meta.is_dir()) || (last && meta.is_dir()) {
            quarantine(layout, &walk, &inside, report)?;
            break;
        }
    }
    config::write_managed(&path, content)?;
    report.restored.push(rel.display().to_string());
    Ok(())
}

fn parents_are_real(root: &Path, rel: &Path) -> bool {
    rel.ancestors().skip(1).filter(|a| !a.as_os_str().is_empty()).all(|a| fs::symlink_metadata(root.join(a)).is_ok_and(|m| m.is_dir()))
}

fn quarantine(layout: &Layout, path: &Path, rel: &Path, report: &mut RepairReport) -> Result<(), ComfyError> {
    let base = layout.quarantine();
    let mut target = base.join(rel);
    let mut n = 1u32;
    while fs::symlink_metadata(&target).is_ok() {
        target = base.join(format!("{n}")).join(rel);
        n = n.checked_add(1).ok_or(ComfyError::BadPath("too many quarantined files"))?;
    }
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir).map_err(io)?;
    }
    fs::rename(path, &target).map_err(io)?;
    report.quarantined.push(rel.display().to_string());
    Ok(())
}

/// Files and links below `root` (links are not followed), bounded in depth and number.
fn walk(root: &Path) -> Result<Vec<PathBuf>, ComfyError> {
    let mut found = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(root.join(&dir)).map_err(io)? {
            let entry = entry.map_err(io)?;
            let rel = dir.join(entry.file_name());
            if entry.file_type().map_err(io)?.is_dir() {
                if rel.components().count() < 64 {
                    stack.push(rel);
                }
            } else {
                found.push(rel);
            }
            if found.len() > 100_000 {
                return Err(ComfyError::BadPath("too many files"));
            }
        }
    }
    Ok(found)
}

fn check_sources(layout: &Layout, pin: &Pin, report: &mut RepairReport) -> Result<(), ComfyError> {
    let archive = layout.archive_path(pin);
    let verified = sha256_file(&archive, pin.size_bytes).is_ok_and(|(digest, _)| digest == pin.archive_sha256);
    if !verified {
        report.problems.push("the downloaded archive is missing or changed; reinstall it".into());
        return Ok(());
    }
    let root = layout.app_dir(&pin.tag);
    if fs::symlink_metadata(&root).is_ok_and(|m| !m.is_dir()) {
        quarantine(layout, &root, Path::new("app"), report)?;
    }
    fs::create_dir_all(&root).map_err(io)?;
    let wanted: BTreeSet<PathBuf> = for_each_file(&archive, |rel, data| restore(layout, &root, rel, data, report))?;
    for rel in walk(&root)? {
        if !wanted.contains(&rel) {
            quarantine(layout, &root.join(&rel), &rel, report)?;
        }
    }
    Ok(())
}

/// Checks and repairs the install recorded in `layout`, with the shipped custom node list.
pub fn repair(layout: &Layout) -> Result<RepairReport, ComfyError> {
    repair_with(layout, &NodeList::shipped()?)
}

/// [`repair`] with a given custom node list.
pub fn repair_with(layout: &Layout, list: &NodeList) -> Result<RepairReport, ComfyError> {
    let record = Record::load(layout)?;
    let approvals = Approvals::from_json(&read_small(&layout.approvals())?)?;
    if !approvals.is_approved(&record.pin) {
        return Err(ComfyError::NotApproved);
    }
    let mut report = RepairReport { restored: Vec::new(), quarantined: Vec::new(), problems: Vec::new(), state: InstallState::Ready };
    check_sources(layout, &record.pin, &mut report)?;
    // Besides the token node only unchanged nodes of the list stay.
    let nodes = layout.custom_nodes();
    if nodes.is_dir() {
        let own = Path::new(config::TOKEN_NODE_NAME).join("__init__.py");
        let verified = list.verified(layout);
        for rel in walk(&nodes)? {
            if rel != own && !verified.iter().any(|n| rel.starts_with(&n.name)) {
                quarantine(layout, &nodes.join(&rel), &Path::new("custom_nodes").join(&rel), &mut report)?;
            }
        }
    }
    let base = layout.base_dir();
    for (path, content) in config::managed_files(layout, &record.models_dir)? {
        let rel = path.strip_prefix(&base).map_err(|_| ComfyError::BadPath("managed file outside the directory"))?;
        restore(layout, &base, rel, content.as_bytes(), &mut report)?;
    }
    let lock_ok = sha256_file(&layout.lock_file(), MAX_LOCK).is_ok_and(|(digest, _)| digest == record.pin.lock_sha256);
    if !lock_ok {
        report.problems.push("the package lock is missing or changed; reinstall the environment".into());
    }
    if !layout.python().is_file() {
        report.problems.push("the Python environment is missing; reinstall it".into());
    }
    if !report.problems.is_empty() {
        report.state = InstallState::Broken;
    }
    Ok(report)
}

/// Largest package lock accepted.
pub const MAX_LOCK: u64 = 4 * 1024 * 1024;
