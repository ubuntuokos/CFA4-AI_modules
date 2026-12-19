//! The catalogue snapshot: a JSON file the user imports (plan §5 source (a), §6c.1 Ü8).
//!
//! The format is CFA4's own and versioned; it does not read `build.nvidia.com` pages and there is no
//! code here that opens a connection. The snapshot's SHA-256 is the first link of the provenance
//! chain (snapshot hash -> model -> artifact hash): every entry carries it.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;

use cfa4_ai_models::{Sha256Hex, sha256_reader};
use serde::{Deserialize, Serialize};

use crate::entry::{CatalogEntry, RawEntry, parse_time};
use crate::error::CatalogError;

/// The provider id every snapshot must carry.
pub const PROVIDER_ID: &str = "nvidia_build";
/// The format name every snapshot must carry.
pub const FORMAT: &str = "cfa4-catalog-snapshot";
/// The one version this build reads.
pub const VERSION: u32 = 1;
/// Largest snapshot accepted (bytes); a bigger file is refused before it is parsed.
pub const MAX_SNAPSHOT_BYTES: u64 = 16 * 1024 * 1024;
/// Most entries in one snapshot.
pub const MAX_ENTRIES: usize = 20_000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSnapshot {
    format: String,
    version: u32,
    provider: String,
    generated_at: String,
    entries: Vec<RawEntry>,
}

/// Where a snapshot came from. Only the user's import exists in F1; a signed index fetched on the
/// user's command is a later addition (plan §5 source (b)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotOrigin {
    UserImport,
}

/// The provenance of a parsed snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Provenance {
    pub origin: SnapshotOrigin,
    /// SHA-256 of the exact bytes imported.
    pub sha256: Sha256Hex,
    pub size_bytes: u64,
    /// When the snapshot says it was made (Unix seconds, UTC).
    pub generated_at_unix: i64,
    /// When the user imported it (Unix seconds, UTC; given by the caller, this crate has no clock).
    pub imported_at_unix: i64,
}

/// A validated catalogue snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub provenance: Provenance,
    pub entries: Vec<CatalogEntry>,
}

impl Snapshot {
    /// Parses snapshot bytes. The size limit is checked first; any invalid entry refuses the whole
    /// snapshot (no half-trusted catalogue).
    pub fn parse(bytes: &[u8], imported_at_unix: i64) -> Result<Self, CatalogError> {
        let size = bytes.len() as u64;
        if size > MAX_SNAPSHOT_BYTES {
            return Err(CatalogError::TooLarge { max: MAX_SNAPSHOT_BYTES });
        }
        let (sha256, _) = sha256_reader(bytes)?;
        let raw: RawSnapshot = serde_json::from_slice(bytes).map_err(|e| CatalogError::Parse(e.to_string()))?;
        if raw.format != FORMAT || raw.version != VERSION {
            return Err(CatalogError::Unsupported { format: raw.format.chars().take(64).collect(), version: raw.version });
        }
        if raw.provider != PROVIDER_ID {
            return Err(CatalogError::WrongProvider(raw.provider.chars().take(64).collect()));
        }
        if raw.entries.len() > MAX_ENTRIES {
            return Err(CatalogError::invalid("entries", "too many", None));
        }
        let generated_at_unix = parse_time("generated_at", &raw.generated_at, None)?;
        let mut seen = BTreeSet::new();
        let mut entries = Vec::with_capacity(raw.entries.len());
        for (i, e) in raw.entries.into_iter().enumerate() {
            let entry = CatalogEntry::from_raw(e, i, generated_at_unix, &sha256)?;
            let key = format!("{}@{}", entry.upstream_id.as_str(), entry.version.as_ref().map_or("", |v| v.as_str()));
            if !seen.insert(key.clone()) {
                return Err(CatalogError::Duplicate(key));
            }
            entries.push(entry);
        }
        Ok(Self { provenance: Provenance { origin: SnapshotOrigin::UserImport, sha256, size_bytes: size, generated_at_unix, imported_at_unix }, entries })
    }

    /// Reads a snapshot file the user chose. At most [`MAX_SNAPSHOT_BYTES`] + 1 bytes are read, so a
    /// huge or endless file cannot fill memory.
    pub fn import_file(path: &Path, imported_at_unix: i64) -> Result<Self, CatalogError> {
        let f = std::fs::File::open(path).map_err(|e| CatalogError::Io(e.to_string()))?;
        let mut buf = Vec::new();
        f.take(MAX_SNAPSHOT_BYTES + 1).read_to_end(&mut buf).map_err(|e| CatalogError::Io(e.to_string()))?;
        Self::parse(&buf, imported_at_unix)
    }

    /// Entries not checked within `max_age_secs` of `now_unix`; they stay in the catalogue, marked.
    pub fn stale_entries(&self, now_unix: i64, max_age_secs: u64) -> Vec<&CatalogEntry> {
        self.entries.iter().filter(|e| e.is_stale(now_unix, max_age_secs)).collect()
    }
}
