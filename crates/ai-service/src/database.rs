//! The existing CFA4 database, found through `db.toml` (CFA4-MODEL-RUNTIME-MANAGER-001 E15, MR-25.3):
//! at start lost decision outcomes are filled in and the vendor runtimes the
//! hardware probe finds are recorded. Without a database the service
//! works as before. A vendor's runtime is recorded only for a GPU of that vendor that is present.

use std::sync::Arc;

use cfa4_ai_runtime_api::HardwareProvider;
use cfa4_ai_store::AiStore;
use cfa4_store::{Store, StoreConfig};

/// Connects and brings the schema up to date, as every CFA4 client of the database does.
///
/// # Errors
/// When the server cannot be reached or a migration fails.
pub async fn open(config: &StoreConfig) -> Result<AiStore, String> {
    let store = Store::connect(config).await.map_err(|e| e.to_string())?;
    store.migrate().await.map_err(|e| e.to_string())?;
    Ok(AiStore::new(store))
}

/// Probes the hardware and records what it found; the number of rows written.
///
/// # Errors
/// When the probe or the database fails.
pub async fn record_hardware(db: &AiStore, hardware: &dyn HardwareProvider) -> Result<usize, String> {
    let report = hardware.probe().await.map_err(|e| e.to_string())?;
    db.record_discovered_runtimes(&report.devices).await.map_err(|e| e.to_string())
}

/// The start-up task of the binary. A failure is only reported on stderr: nothing else needs it.
pub async fn record_at_start(hardware: Arc<dyn HardwareProvider>) {
    let done = async {
        let config = StoreConfig::load().map_err(|e| e.to_string())?;
        let db = open(&config).await?;
        // A crash may have left a finished job without the outcome of its decision.
        db.reconcile_decision_outcomes().await.map_err(|e| e.to_string())?;
        record_hardware(&db, hardware.as_ref()).await
    };
    if let Err(e) = done.await {
        eprintln!("cfa4-ai-service: the hardware was not recorded: {e}");
    }
}
