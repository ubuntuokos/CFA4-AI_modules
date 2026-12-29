// SPDX-License-Identifier: GPL-3.0-or-later
//! The result of a step, by reference, and the check that it is still there.

use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Reference to a produced file. The file itself is never stored in the database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputRef {
    pub asset: String,
    pub sha256: String,
    pub size: u64,
}

/// Whether a referenced result is still intact.
pub trait OutputVerifier {
    fn matches(&self, output: &OutputRef) -> bool;
}

/// Checks files below one root directory: `asset` is a relative path.
pub struct FileVerifier {
    root: PathBuf,
}

impl FileVerifier {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn resolve(&self, asset: &str) -> Option<PathBuf> {
        let relative = Path::new(asset);
        if !relative.components().all(|c| matches!(c, Component::Normal(_))) {
            return None;
        }
        // a symlink must not lead out of the root
        let root = self.root.canonicalize().ok()?;
        let path = root.join(relative).canonicalize().ok()?;
        path.starts_with(&root).then_some(path)
    }
}

impl OutputVerifier for FileVerifier {
    fn matches(&self, output: &OutputRef) -> bool {
        let Some(path) = self.resolve(&output.asset) else {
            return false;
        };
        // a FIFO or a device would block or never end: only a regular file of the right size is read
        if !std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == output.size) {
            return false;
        }
        let Ok(file) = File::open(&path) else {
            return false;
        };
        let mut reader = file.take(output.size);
        let mut hasher = Sha256::new();
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => match buffer.get(..n) {
                    Some(chunk) => hasher.update(chunk),
                    None => return false,
                },
                Err(_) => return false,
            }
        }
        let hex: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
        hex == output.sha256
    }
}
