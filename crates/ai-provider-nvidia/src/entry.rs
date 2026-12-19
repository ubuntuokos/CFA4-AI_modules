//! One catalogue entry: what the source says about a model, as metadata only.
//!
//! There is no download URL, no file hash and no endpoint in an entry: the catalogue only tells
//! the user that a model exists and what the source claims about it (plan §6c.2 `provider_entry`).
//! Values the source does not give stay `None` ("unknown"), never guessed. Values the source states
//! (`asserted`, licence, context size) are the source's claims; CFA4's own measurements are kept
//! elsewhere and never mixed with them (plan §5, D4, §6c.5).

use std::collections::BTreeMap;

use cfa4_ai_models::{ModelId, Revision, Sha256Hex, Source, SourceStatus, SourceTrust};
use serde::{Deserialize, Serialize};

use crate::error::CatalogError;

/// Longest list of modalities, tasks, languages or asserted values one entry may carry.
pub const MAX_MODALITIES: usize = 16;
pub const MAX_TASKS: usize = 32;
pub const MAX_LANGUAGES: usize = 128;
pub const MAX_ASSERTED: usize = 32;

/// The model key prefix: a catalogue entry never collides with a model of another source.
pub const KEY_PREFIX: &str = "nvidia-build/";

/// The licence as the source states it. A missing or unclear licence warns later; it never blocks here
/// (owner decision 2026-11-07, plan D2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryLicense {
    /// An SPDX id or the source's own name for the terms.
    pub id: String,
    /// Where the terms are written (`https` only).
    #[serde(default)]
    pub terms_url: Option<String>,
}

/// An entry as written in the snapshot (unvalidated). Unknown fields are refused, so a field such as
/// `download_url` cannot slip in.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawEntry {
    pub upstream_id: String,
    pub display_name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub doc_url: Option<String>,
    #[serde(default)]
    pub modalities: Vec<String>,
    #[serde(default)]
    pub tasks: Vec<String>,
    #[serde(default)]
    pub languages: Option<Vec<String>>,
    #[serde(default)]
    pub context_tokens: Option<u64>,
    #[serde(default)]
    pub license: Option<EntryLicense>,
    #[serde(default)]
    pub asserted: BTreeMap<String, String>,
    #[serde(default)]
    pub checked_at: Option<String>,
}

/// A validated catalogue entry with its provenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogEntry {
    pub upstream_id: ModelId,
    pub display_name: String,
    /// The pinned version the source states; `None` is "unknown".
    pub version: Option<Revision>,
    pub doc_url: Option<String>,
    pub modalities: Vec<String>,
    pub tasks: Vec<String>,
    /// Languages the source states; `None` is "unknown", an empty list is not allowed.
    pub languages: Option<Vec<String>>,
    pub context_tokens: Option<u64>,
    pub license: Option<EntryLicense>,
    /// What the source claims (for example a VRAM need), as text; never a CFA4 measurement.
    pub asserted: BTreeMap<String, String>,
    /// When the source or the user checked this entry (Unix seconds, UTC).
    pub checked_at_unix: i64,
    /// SHA-256 of the whole snapshot this entry came from (the start of the provenance chain).
    pub source_sha256: Sha256Hex,
}

fn text(field: &'static str, s: &str, max: usize, idx: usize) -> Result<(), CatalogError> {
    if s.trim().is_empty() {
        return Err(CatalogError::invalid(field, "empty", Some(idx)));
    }
    if s.len() > max {
        return Err(CatalogError::invalid(field, "too long", Some(idx)));
    }
    if s.chars().any(char::is_control) {
        return Err(CatalogError::invalid(field, "control character", Some(idx)));
    }
    Ok(())
}

fn tokens(field: &'static str, v: &[String], max: usize, idx: usize) -> Result<(), CatalogError> {
    if v.len() > max {
        return Err(CatalogError::invalid(field, "too many", Some(idx)));
    }
    for t in v {
        if t.is_empty() || t.len() > 48 || !t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) {
            return Err(CatalogError::invalid(field, "bad token", Some(idx)));
        }
    }
    Ok(())
}

fn https(field: &'static str, url: &str, idx: usize) -> Result<(), CatalogError> {
    Source { url: url.to_owned(), trust: SourceTrust::Unverified, status: SourceStatus::Ok }
        .validate()
        .map_err(|_| CatalogError::invalid(field, "not a plain https URL", Some(idx)))
}

/// Parses an RFC 3339 time into Unix seconds (chrono does the calendar work).
pub(crate) fn parse_time(field: &'static str, s: &str, entry: Option<usize>) -> Result<i64, CatalogError> {
    chrono::DateTime::parse_from_rfc3339(s).map(|t| t.timestamp()).map_err(|_| CatalogError::invalid(field, "not an RFC 3339 time", entry))
}

impl CatalogEntry {
    pub(crate) fn from_raw(raw: RawEntry, idx: usize, snapshot_time: i64, source_sha256: &Sha256Hex) -> Result<Self, CatalogError> {
        let upstream_id = ModelId::new(&raw.upstream_id).map_err(|_| CatalogError::invalid("upstream_id", "not a model id", Some(idx)))?;
        text("display_name", &raw.display_name, 128, idx)?;
        let version = match raw.version.as_deref() {
            Some(v) => Some(Revision::new(v).map_err(|_| CatalogError::invalid("version", "empty, floating or bad character", Some(idx)))?),
            None => None,
        };
        if let Some(u) = &raw.doc_url {
            https("doc_url", u, idx)?;
        }
        tokens("modalities", &raw.modalities, MAX_MODALITIES, idx)?;
        tokens("tasks", &raw.tasks, MAX_TASKS, idx)?;
        if let Some(l) = &raw.languages {
            if l.is_empty() {
                return Err(CatalogError::invalid("languages", "empty list (use no field for unknown)", Some(idx)));
            }
            tokens("languages", l, MAX_LANGUAGES, idx)?;
        }
        if let Some(l) = &raw.license {
            text("license", &l.id, 256, idx)?;
            if let Some(u) = &l.terms_url {
                https("license terms_url", u, idx)?;
            }
        }
        if raw.asserted.len() > MAX_ASSERTED {
            return Err(CatalogError::invalid("asserted", "too many", Some(idx)));
        }
        for (k, v) in &raw.asserted {
            if k.is_empty() || k.len() > 64 || !k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
                return Err(CatalogError::invalid("asserted key", "bad key", Some(idx)));
            }
            text("asserted value", v, 256, idx)?;
        }
        let checked_at_unix = match &raw.checked_at {
            Some(t) => parse_time("checked_at", t, Some(idx))?,
            None => snapshot_time,
        };
        Ok(Self {
            upstream_id,
            display_name: raw.display_name,
            version,
            doc_url: raw.doc_url,
            modalities: raw.modalities,
            tasks: raw.tasks,
            languages: raw.languages,
            context_tokens: raw.context_tokens,
            license: raw.license,
            asserted: raw.asserted,
            checked_at_unix,
            source_sha256: source_sha256.clone(),
        })
    }

    /// The model-manager key of this entry: `nvidia-build/<upstream id>` (a catalogue entry is
    /// `discovered`, never installed; plan §6c.3).
    pub fn model_key(&self) -> Result<ModelId, CatalogError> {
        Ok(ModelId::new(&format!("{KEY_PREFIX}{}", self.upstream_id.as_str()))?)
    }

    /// Whether the entry was last checked more than `max_age_secs` before `now_unix`.
    /// A stale entry is marked, never dropped (plan §6c.5 item 4). A check time in the future is fresh.
    pub fn is_stale(&self, now_unix: i64, max_age_secs: u64) -> bool {
        let age = now_unix.saturating_sub(self.checked_at_unix);
        age > 0 && age.unsigned_abs() > max_age_secs
    }
}
