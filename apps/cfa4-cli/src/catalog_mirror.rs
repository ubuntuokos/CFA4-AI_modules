//! The PostgreSQL side of the model catalogue (CFA4-NVIDIA-BUILD-MODEL-MANAGER-001, E1b).
//!
//! `cfa4-engine` hands a good, user-imported catalogue snapshot to a [`CatalogJournal`]; this one
//! writes it into `ai.provider_catalog` / `ai.provider_entry` through `cfa4-ai-store`. The import is a
//! user action, so `record` waits (at most [`WAIT`]) for the database's answer and the engine can say
//! truthfully whether the catalogue was stored. Nothing here downloads or installs anything.

use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::time::Duration;

use cfa4_ai_provider_nvidia::{CatalogEntry, PROVIDER_ID, Snapshot};
use cfa4_ai_store::{AiStore, CatalogEntryRow, NewCatalog};
use cfa4_engine::models_catalog::CatalogJournal;
use cfa4_store::{Store, StoreConfig};

/// Longest the user's import waits for the database.
const WAIT: Duration = Duration::from_secs(10);

type Job = (NewCatalog, std::sync::mpsc::Sender<Result<(), String>>);

pub struct CatalogMirror {
    tx: SyncSender<Job>,
}

/// The rows of a snapshot (pure; the unknown stays `None` / empty).
pub fn to_new_catalog(snapshot: &Snapshot) -> NewCatalog {
    NewCatalog {
        provider: PROVIDER_ID.to_owned(),
        snapshot_sha256: snapshot.provenance.sha256.as_str().to_owned(),
        generated_at: snapshot.provenance.generated_at_unix,
        imported_at: snapshot.provenance.imported_at_unix,
        entries: snapshot.entries.iter().map(row).collect(),
    }
}

fn row(e: &CatalogEntry) -> CatalogEntryRow {
    CatalogEntryRow {
        upstream_id: e.upstream_id.as_str().to_owned(),
        version: e.version.as_ref().map(|v| v.as_str().to_owned()).unwrap_or_default(),
        display_name: e.display_name.clone(),
        doc_url: e.doc_url.clone(),
        modalities: e.modalities.clone(),
        tasks: e.tasks.clone(),
        languages: e.languages.clone(),
        context_tokens: e.context_tokens.and_then(|c| i64::try_from(c).ok()),
        license_id: e.license.as_ref().map(|l| l.id.clone()),
        license_terms_url: e.license.as_ref().and_then(|l| l.terms_url.clone()),
        asserted: serde_json::to_value(&e.asserted).unwrap_or_else(|_| serde_json::json!({})),
        checked_at: e.checked_at_unix,
        source_sha256: e.source_sha256.as_str().to_owned(),
    }
}

impl CatalogMirror {
    /// Connect, bring the schema up to date and start the writer thread; waits at most `startup`.
    /// An error means there is no mirror and the catalogue stays in memory.
    pub fn start(config: StoreConfig, startup: Duration) -> Result<CatalogMirror, String> {
        let (tx, rx) = sync_channel::<Job>(1);
        let (ready_tx, ready_rx) = channel::<Result<(), String>>();
        std::thread::Builder::new()
            .name("cfa4-catalog-mirror".into())
            .spawn(move || {
                // the writer must never take the process down
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(config, rx, ready_tx)));
            })
            .map_err(|e| e.to_string())?;
        match ready_rx.recv_timeout(startup) {
            Ok(Ok(())) => Ok(CatalogMirror { tx }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the catalogue mirror did not start in time".to_owned()),
        }
    }
}

impl CatalogJournal for CatalogMirror {
    fn record(&self, snapshot: &Snapshot) -> Result<(), String> {
        let (reply_tx, reply_rx) = channel();
        self.tx.try_send((to_new_catalog(snapshot), reply_tx)).map_err(|_| "the database writer is busy or gone".to_owned())?;
        reply_rx.recv_timeout(WAIT).map_err(|_| "the database did not answer in time".to_owned())?
    }
}

fn run(config: StoreConfig, rx: Receiver<Job>, ready: std::sync::mpsc::Sender<Result<(), String>>) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            let _ = ready.send(Err(e.to_string()));
            return;
        }
    };
    let opened: Result<AiStore, String> = rt.block_on(async {
        let store = Store::connect(&config).await.map_err(|e| e.to_string())?;
        store.migrate().await.map_err(|e| e.to_string())?;
        Ok(AiStore::new(store))
    });
    let ai = match opened {
        Ok(a) => {
            let _ = ready.send(Ok(()));
            a
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    while let Ok((catalog, reply)) = rx.recv() {
        let result = rt.block_on(ai.put_catalog(&catalog)).map(|_| ()).map_err(|e| e.to_string());
        let _ = reply.send(result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNAPSHOT: &str = include_str!("../../../crates/ai-provider-nvidia/tests/fixtures/valid-snapshot.json");

    #[test]
    fn a_snapshot_becomes_rows_with_the_unknown_left_empty() {
        let snap = Snapshot::parse(SNAPSHOT.as_bytes(), 1_800_000_000).expect("the fixture parses");
        let new = to_new_catalog(&snap);
        assert_eq!(new.provider, PROVIDER_ID);
        assert_eq!(new.entries.len(), snap.entries.len());
        assert_eq!(new.snapshot_sha256, snap.provenance.sha256.as_str());
        assert!(new.entries.iter().all(|e| e.asserted.is_object() && e.source_sha256 == new.snapshot_sha256));
        let unknown_version = snap.entries.iter().position(|e| e.version.is_none());
        if let Some(i) = unknown_version {
            assert_eq!(new.entries[i].version, "");
        }
    }

    /// The whole path against a throw-away PostgreSQL cluster: the journal stores the catalogue and
    /// the rows read back; a second import replaces them. Skipped without PostgreSQL.
    #[test]
    fn the_journal_stores_the_catalogue_in_postgresql() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let Some((db, store)) = rt.block_on(cfa4_store::testdb::setup()) else { return };
        let mirror = CatalogMirror::start(db.config(), Duration::from_secs(20)).expect("the mirror starts");
        let snap = Snapshot::parse(SNAPSHOT.as_bytes(), 1_800_000_000).expect("the fixture parses");
        mirror.record(&snap).expect("the catalogue is stored");
        let ai = AiStore::new(store);
        let info = rt.block_on(ai.catalog_info(PROVIDER_ID)).expect("info").expect("a catalogue is known");
        assert_eq!(info.entry_count, i64::try_from(snap.entries.len()).expect("count"));
        assert_eq!(info.snapshot_sha256.as_deref(), Some(snap.provenance.sha256.as_str()));
        let rows = rt.block_on(ai.catalog_entries(PROVIDER_ID)).expect("rows");
        assert_eq!(rows.len(), snap.entries.len());
        mirror.record(&snap).expect("a second import replaces the first");
        let again = rt.block_on(ai.catalog_entries(PROVIDER_ID)).expect("rows");
        assert_eq!(again.len(), rows.len());
    }
}
