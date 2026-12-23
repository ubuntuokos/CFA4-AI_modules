//! Catalogue commands of the model manager (CFA4-NVIDIA-BUILD-MODEL-MANAGER-001, E1; plan §6e).
//!
//! | command | what it does |
//! |---|---|
//! | `models.catalog.import` | reads a catalogue snapshot file the user names (`path`, absolute) with the `cfa4-ai-provider-nvidia` parser and keeps it for the session; nothing is downloaded, no connection is opened |
//! | `models.catalog.list` | lists the imported entries (filter by text or task), each with its provenance and a stale marker; what the source does not say stays `null` ("unknown") |
//!
//! The catalogue is metadata only: an entry has no file, no download address and no endpoint, and no
//! command here installs, downloads, accepts or starts anything. A bad snapshot changes nothing (the
//! previous one stays). The PostgreSQL store (`cfa4-ai-store`, L5) is wired in by the application as a
//! [`CatalogJournal`]: it is handed the snapshot after a good import (the import waits a few seconds for its answer, so the reply says truthfully whether it was stored); without a journal (no PostgreSQL) the catalogue lives in memory and the import says so.

use std::path::Path;
use std::sync::Arc;

use cfa4_ai_provider_nvidia::Snapshot;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p, u64_p};
use crate::{EngineError, Result, Session};

/// Default age after which an entry is marked "not fresh" (the user may pass `staleDays`).
const DEFAULT_STALE_DAYS: u64 = 30;
/// Most entries one `models.catalog.list` returns.
const MAX_LIST: usize = 1000;

/// Receives a good snapshot after the import (write-behind; an error is reported, never fatal).
pub trait CatalogJournal: Send + Sync {
    fn record(&self, snapshot: &Snapshot) -> std::result::Result<(), String>;
}

/// The session's catalogue: the last good snapshot and the optional journal.
#[derive(Default)]
pub struct ModelCatalog {
    pub snapshot: Option<Snapshot>,
    pub journal: Option<Arc<dyn CatalogJournal>>,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_secs()).ok()).unwrap_or(0)
}

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.catalog.import";
    let path = str_p(p, "path").ok_or_else(|| bad(C, "`path` is required"))?;
    if !Path::new(path).is_absolute() {
        return Err(bad(C, "`path` must be an absolute path"));
    }
    let snap = Snapshot::import_file(Path::new(path), unix_now()).map_err(|e| bad(C, e.to_string()))?;
    let mut persisted = false;
    let mut note = "no database: the catalogue is kept in memory for this session".to_owned();
    if let Some(j) = &s.model_catalog.journal {
        match j.record(&snap) {
            Ok(()) => {
                persisted = true;
                note.clear();
            }
            Err(e) => note = format!("the database did not take the catalogue ({e}); kept in memory for this session"),
        }
    }
    let out = json!({
        "provider": cfa4_ai_provider_nvidia::PROVIDER_ID,
        "entries": snap.entries.len(),
        "sha256": snap.provenance.sha256.as_str(),
        "generatedAtUnix": snap.provenance.generated_at_unix,
        "persisted": persisted,
        "note": note,
    });
    s.model_catalog.snapshot = Some(snap);
    Ok(out)
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    const C: &str = "models.catalog.list";
    let days = u64_p(p, "staleDays").unwrap_or(DEFAULT_STALE_DAYS);
    if days == 0 || days > 36_500 {
        return Err(bad(C, "`staleDays` must be 1 to 36500"));
    }
    let Some(snap) = &s.model_catalog.snapshot else {
        return Ok(json!({"imported": false, "entries": []}));
    };
    let text = str_p(p, "text").map(str::to_lowercase);
    let task = str_p(p, "task");
    let max_age = days.saturating_mul(86_400);
    let now = unix_now();
    let rows: Vec<Value> = snap
        .entries
        .iter()
        .filter(|e| text.as_ref().is_none_or(|t| e.upstream_id.as_str().contains(t.as_str()) || e.display_name.to_lowercase().contains(t.as_str())))
        .filter(|e| task.is_none_or(|t| e.tasks.iter().any(|x| x == t)))
        .take(MAX_LIST)
        .map(|e| {
            json!({
                "key": e.model_key().ok().map(|k| k.as_str().to_owned()),
                "upstreamId": e.upstream_id.as_str(),
                "name": e.display_name,
                "version": e.version.as_ref().map(|v| v.as_str()),
                "docUrl": e.doc_url,
                "modalities": e.modalities,
                "tasks": e.tasks,
                "languages": e.languages,
                "contextTokens": e.context_tokens,
                "license": e.license,
                "asserted": e.asserted,
                "checkedAtUnix": e.checked_at_unix,
                "stale": e.is_stale(now, max_age),
                "sourceSha256": e.source_sha256.as_str(),
                "state": "discovered",
            })
        })
        .collect();
    Ok(json!({"imported": true, "sha256": snap.provenance.sha256.as_str(), "total": snap.entries.len(), "entries": rows}))
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![
        q("models.catalog.import", "Import Model Catalogue Snapshot", r#"{"path":string}"#, import),
        q("models.catalog.list", "List Model Catalogue", r#"{"text":string?,"task":string?,"staleDays":int?}"#, list),
    ]
}

impl From<cfa4_ai_provider_nvidia::CatalogError> for EngineError {
    fn from(e: cfa4_ai_provider_nvidia::CatalogError) -> Self {
        EngineError::Other(e.to_string())
    }
}
