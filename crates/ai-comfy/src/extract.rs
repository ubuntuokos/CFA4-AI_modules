//! Safe unpacking of the verified source archive (a GitHub tag `tar.gz` with one top directory).
//! The archive is hostile input: only plain files and directories below that directory are taken,
//! and count and size are bounded.

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;

use crate::error::{ComfyError, io};

/// Bounds of one archive.
const MAX_ENTRIES: usize = 50_000;
const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_TOTAL: u64 = 1024 * 1024 * 1024;

/// Calls `visit` with the path (below the top directory) and content of every file.
pub fn for_each_file(archive: &Path, mut visit: impl FnMut(&Path, &[u8]) -> Result<(), ComfyError>) -> Result<BTreeSet<PathBuf>, ComfyError> {
    let file = fs::File::open(archive).map_err(io)?;
    let mut tar = tar::Archive::new(GzDecoder::new(file));
    let mut seen = BTreeSet::new();
    let mut total = 0u64;
    for (n, entry) in tar.entries().map_err(io)?.enumerate() {
        if n >= MAX_ENTRIES {
            return Err(ComfyError::BadArchive("too many entries"));
        }
        let mut entry = entry.map_err(io)?;
        let kind = entry.header().entry_type();
        // `git archive` adds a global pax header with the commit id.
        if kind.is_dir() || kind == tar::EntryType::XGlobalHeader {
            continue;
        }
        if !kind.is_file() {
            return Err(ComfyError::BadArchive("links and special files are not accepted"));
        }
        let path = entry.path().map_err(io)?.into_owned();
        let mut parts = path.components();
        parts.next();
        let rel: PathBuf = parts.collect();
        if rel.as_os_str().is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(ComfyError::BadArchive("unsafe path"));
        }
        let mut data = Vec::new();
        (&mut entry).take(MAX_FILE.saturating_add(1)).read_to_end(&mut data).map_err(io)?;
        total = total.saturating_add(data.len() as u64);
        if data.len() as u64 > MAX_FILE || total > MAX_TOTAL {
            return Err(ComfyError::BadArchive("too large"));
        }
        if !seen.insert(rel.clone()) {
            return Err(ComfyError::BadArchive("duplicate path"));
        }
        visit(&rel, &data)?;
    }
    if seen.is_empty() {
        return Err(ComfyError::BadArchive("no files"));
    }
    Ok(seen)
}
