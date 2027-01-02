//! The custom nodes CFA4 allows (CU-F4). A custom node is arbitrary code, so only a node of this
//! fixed list is loaded, and only while its files still hash to the listed value.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::error::{ComfyError, io};
use crate::install::Layout;

/// The list shipped with CFA4. It is empty until a node is reviewed and pinned.
const SHIPPED: &str = include_str!("../assets/custom-nodes.toml");
const MAX_FILES: usize = 10_000;
const MAX_TREE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomNode {
    /// Folder name under `custom_nodes/`.
    pub name: String,
    pub source_url: String,
    pub commit: String,
    /// [`tree_sha256`] of the folder.
    pub sha256: String,
    pub licence: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeList {
    #[serde(default, rename = "node")]
    pub nodes: Vec<CustomNode>,
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl NodeList {
    pub fn parse(text: &str) -> Result<Self, ComfyError> {
        let list: Self = toml::from_str(text).map_err(|e| ComfyError::BadRecord(e.to_string()))?;
        for (i, n) in list.nodes.iter().enumerate() {
            let plain = !n.name.is_empty() && n.name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
            let taken = n.name == crate::config::TOKEN_NODE_NAME || list.nodes.iter().take(i).any(|o| o.name == n.name);
            if !plain || taken || !n.source_url.starts_with("https://") || !hex(&n.commit, 40) || !hex(&n.sha256, 64) || n.licence.is_empty() {
                return Err(ComfyError::BadRecord(format!("custom node entry {i} is not valid")));
            }
        }
        Ok(list)
    }

    pub fn shipped() -> Result<Self, ComfyError> {
        Self::parse(SHIPPED)
    }

    /// The listed nodes that are installed and unchanged.
    pub fn verified(&self, layout: &Layout) -> Vec<&CustomNode> {
        self.nodes.iter().filter(|n| tree_sha256(&layout.custom_nodes().join(&n.name)).is_ok_and(|h| h == n.sha256)).collect()
    }
}

/// SHA-256 over the sorted relative paths, sizes and contents of a folder. Links are refused.
pub fn tree_sha256(root: &Path) -> Result<String, ComfyError> {
    if !fs::symlink_metadata(root).map_err(io)?.is_dir() {
        return Err(ComfyError::BadPath("the node is not a folder"));
    }
    let mut files: Vec<PathBuf> = Vec::new();
    let mut stack = vec![PathBuf::new()];
    let (mut bytes, mut entries) = (0u64, 0usize);
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(root.join(&dir)).map_err(io)? {
            let entry = entry.map_err(io)?;
            let rel = dir.join(entry.file_name());
            let kind = entry.file_type().map_err(io)?;
            entries = entries.saturating_add(1);
            if entries > MAX_FILES {
                return Err(ComfyError::BadPath("too many files"));
            }
            if kind.is_dir() {
                stack.push(rel);
            } else if kind.is_file() {
                bytes = bytes.saturating_add(entry.metadata().map_err(io)?.len());
                files.push(rel);
            } else {
                return Err(ComfyError::BadPath("the node holds a link or special file"));
            }
        }
    }
    if bytes > MAX_TREE_BYTES {
        return Err(ComfyError::BadPath("the node is too large"));
    }
    files.sort();
    let mut hash = Sha256::new();
    for rel in files {
        let data = fs::read(root.join(&rel)).map_err(io)?;
        hash.update(rel.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update((data.len() as u64).to_le_bytes());
        hash.update(&data);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
