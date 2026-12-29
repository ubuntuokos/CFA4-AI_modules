// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 the CFA4 contributors

//! `.cfamusic`: a zip of `manifest.json` and `assets/<sha256>`, all entries stored uncompressed.
//!
//! The file is read as hostile input. No path comes from the package: entry names are built from the
//! hashes of the manifest, so nothing can be written outside the target folder.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::{MusicError, MusicProject};

pub const EXTENSION: &str = "cfamusic";
const MANIFEST: &str = "manifest.json";

/// Size limits of a package.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub manifest_bytes: u64,
    pub asset_bytes: u64,
    pub total_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { manifest_bytes: 16 << 20, asset_bytes: 4 << 30, total_bytes: 64 << 30 }
    }
}

fn entry_name(sha256: &str) -> String {
    format!("assets/{sha256}")
}

/// Copies exactly `len` bytes and checks their hash.
fn copy_checked(mut from: impl Read, mut to: impl Write, len: u64, sha256: &str) -> Result<(), MusicError> {
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut seen = 0u64;
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            break;
        }
        seen = seen.saturating_add(n as u64);
        let chunk = buf.get(..n).filter(|_| seen <= len).ok_or_else(|| MusicError::Package("asset longer than declared".into()))?;
        hash.update(chunk);
        to.write_all(chunk)?;
    }
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if seen != len || hex != sha256 {
        return Err(MusicError::Package("asset does not match its hash or size".into()));
    }
    Ok(())
}

fn check_sizes(project: &MusicProject, limits: Limits) -> Result<(), MusicError> {
    let mut total = 0u64;
    for a in project.assets() {
        if a.bytes > limits.asset_bytes {
            return Err(MusicError::Limit("asset size"));
        }
        total = total.saturating_add(a.bytes);
    }
    if total > limits.total_bytes {
        return Err(MusicError::Limit("package size"));
    }
    Ok(())
}

/// Saves the whole project. `sources` gives the file of every asset, keyed by hash. An existing
/// package at `dest` is replaced only after the new one is complete.
pub fn save(dest: &Path, project: &MusicProject, sources: &BTreeMap<String, PathBuf>) -> Result<(), MusicError> {
    save_with(dest, project, sources, Limits::default())
}

pub fn save_with(dest: &Path, project: &MusicProject, sources: &BTreeMap<String, PathBuf>, limits: Limits) -> Result<(), MusicError> {
    project.validate()?;
    check_sizes(project, limits)?;
    let manifest = serde_json::to_vec_pretty(project)?;
    if manifest.len() as u64 > limits.manifest_bytes {
        return Err(MusicError::Limit("manifest size"));
    }
    let dir = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let mut zip = ZipWriter::new(tmp.as_file_mut());
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file(MANIFEST, stored)?;
    zip.write_all(&manifest)?;
    for asset in project.assets() {
        let source = sources.get(&asset.sha256).ok_or_else(|| MusicError::Invalid(format!("no file for asset {}", asset.name)))?;
        zip.start_file(entry_name(&asset.sha256), stored.large_file(asset.bytes >= u64::from(u32::MAX)))?;
        copy_checked(File::open(source)?, &mut zip, asset.bytes, &asset.sha256)?;
    }
    zip.finish()?;
    tmp.as_file().sync_all()?;
    tmp.persist(dest).map_err(|e| MusicError::Io(e.error))?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

/// Restores a project into `target`, which must not exist yet. Returns the project and the file of
/// every asset. Nothing is left behind if the package is refused.
pub fn open(package: &Path, target: &Path) -> Result<(MusicProject, BTreeMap<String, PathBuf>), MusicError> {
    open_with(package, target, Limits::default())
}

pub fn open_with(package: &Path, target: &Path, limits: Limits) -> Result<(MusicProject, BTreeMap<String, PathBuf>), MusicError> {
    let mut zip = ZipArchive::new(File::open(package)?)?;
    let mut manifest = Vec::new();
    {
        let entry = zip.by_name(MANIFEST)?;
        if entry.compression() != CompressionMethod::Stored {
            return Err(MusicError::Package("compressed entry".into()));
        }
        entry.take(limits.manifest_bytes.saturating_add(1)).read_to_end(&mut manifest)?;
    }
    if manifest.len() as u64 > limits.manifest_bytes {
        return Err(MusicError::Limit("manifest size"));
    }
    let project: MusicProject = serde_json::from_slice(&manifest)?;
    project.validate()?;
    check_sizes(&project, limits)?;
    if zip.len() != project.assets().len().saturating_add(1) {
        return Err(MusicError::Package("entries do not match the manifest".into()));
    }
    if target.try_exists()? {
        return Err(MusicError::Package("target folder already exists".into()));
    }
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    // Extract beside the target and rename at the end; the temporary folder cleans itself up.
    let staging = tempfile::tempdir_in(parent)?;
    for asset in project.assets() {
        let entry = zip.by_name(&entry_name(&asset.sha256))?;
        if entry.compression() != CompressionMethod::Stored {
            return Err(MusicError::Package("compressed entry".into()));
        }
        let file = File::create_new(staging.path().join(&asset.sha256))?;
        copy_checked(entry, &file, asset.bytes, &asset.sha256)?;
        file.sync_all()?;
    }
    fs::rename(staging.path(), target)?;
    let files = project.assets().iter().map(|a| (a.sha256.clone(), target.join(&a.sha256))).collect();
    Ok((project, files))
}
