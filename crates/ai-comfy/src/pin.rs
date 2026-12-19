//! The pinned ComfyUI release (`comfy-pin.toml`): source, tag, commit, archive hash, size, licence.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::ComfyError;

/// Largest archive a pin may name (the source archive is small; this stops a hostile pin).
pub const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const OFFICIAL_PREFIX: &str = "https://github.com/comfyanonymous/ComfyUI/archive/";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    /// Official source archive of the tag.
    pub source_url: String,
    pub tag: String,
    /// The commit the tag points to (40 hex).
    pub commit: String,
    /// SHA-256 of the archive (64 lowercase hex).
    pub archive_sha256: String,
    pub size_bytes: u64,
    /// Shown in the approval window (ComfyUI: GPL-3.0).
    pub licence: String,
    /// SHA-256 of the locked package set (`uv` lock), 64 lowercase hex.
    pub lock_sha256: String,
}

fn hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Pin {
    /// Parses and validates a pin from TOML.
    pub fn from_toml(text: &str) -> Result<Self, ComfyError> {
        if text.len() > 16 * 1024 {
            return Err(ComfyError::BadPin("pin file too large"));
        }
        let pin: Pin = toml::from_str(text).map_err(|_| ComfyError::BadPin("not valid pin TOML"))?;
        pin.validate()?;
        Ok(pin)
    }

    pub fn validate(&self) -> Result<(), ComfyError> {
        let tag_ok = !self.tag.is_empty()
            && self.tag.len() <= 64
            && self.tag.starts_with('v')
            && self.tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        if !tag_ok {
            return Err(ComfyError::BadPin("tag must be a release tag like v0.48.0, never latest or a branch"));
        }
        if !self.source_url.starts_with(OFFICIAL_PREFIX) || self.source_url.contains("..") || self.source_url.contains('?') {
            return Err(ComfyError::BadPin("source must be the official ComfyUI archive on GitHub"));
        }
        if !hex(&self.commit, 40) {
            return Err(ComfyError::BadPin("commit must be 40 lowercase hex"));
        }
        if !hex(&self.archive_sha256, 64) || !hex(&self.lock_sha256, 64) {
            return Err(ComfyError::BadPin("hashes must be 64 lowercase hex"));
        }
        if self.size_bytes == 0 || self.size_bytes > MAX_ARCHIVE_BYTES {
            return Err(ComfyError::BadPin("size out of range"));
        }
        if self.licence.trim().is_empty() || self.licence.len() > 64 {
            return Err(ComfyError::BadPin("licence missing"));
        }
        Ok(())
    }

    /// Identity of the pin: an approval holds for exactly this digest, so a new pin needs a new approval.
    pub fn digest(&self) -> String {
        let mut h = Sha256::new();
        for part in [&self.source_url, &self.tag, &self.commit, &self.archive_sha256, &self.lock_sha256, &self.licence] {
            h.update(part.as_bytes());
            h.update([0u8]);
        }
        h.update(self.size_bytes.to_le_bytes());
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}
