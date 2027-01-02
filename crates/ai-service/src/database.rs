//! The existing CFA4 database, found through `db.toml` (CFA4-MODEL-RUNTIME-MANAGER-001 E15, MR-25.3):
//! at start lost decision outcomes are filled in and the vendor runtimes the
//! hardware probe finds are recorded. Without a database the service
//! works as before. A vendor's runtime is recorded only for a GPU of that vendor that is present.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use cfa4_ai_runtime_api::*;
use cfa4_ai_store::{AiStore, NewRuntimeProvider};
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

/// Enters the Amperite provider into the registry (SZ4d): the provider row, the pinned technology
/// and `discovered` (L0) evidence per eligible card. A stored row and stored evidence stay as they
/// are, so a later validation is not undone. A `validation_pending` provider is never chosen
/// automatically (25.2 point 5).
///
/// # Errors
/// When the database refuses a record.
pub async fn record_amperite(db: &AiStore, devices: &[DeviceProfile], executable: &Path, tasks: &[InferenceTask]) -> Result<(), String> {
    let cards = cfa4_amperite_adapter::eligible(devices);
    if cards.is_empty() {
        return Ok(());
    }
    let pin = cfa4_amperite_adapter::pin;
    let (id, version) = (cfa4_amperite_adapter::PROVIDER_ID, pin("CFA4_AMPERITE_GIT_COMMIT"));
    let limit = "NVIDIA sm_86 only; built locally by the user; not validated";
    let db_error = |e: cfa4_store::StoreError| e.to_string();
    if db.runtime_provider(id).await.map_err(db_error)?.is_none() {
        let row = NewRuntimeProvider {
            provider_id: id.into(),
            display_name: "Amperite".into(),
            kind: "amperite".into(),
            crate_name: Some("cfa4-amperite-adapter".into()),
            binary: executable.to_str().map(str::to_owned),
            process_command: None,
            version: version.into(),
            manifest_sha256: None,
            tasks: tasks.iter().map(|t| t.capability_id().to_owned()).collect(),
            formats: vec!["basalt".into()],
            devices: vec!["cuda".into()],
            license_id: Some("MIT".into()),
            limitations: limit.into(),
            status: ProviderStatus::ValidationPending.as_str().into(),
            enabled: true,
        };
        db.put_runtime_provider(&row).await.map_err(db_error)?;
    }
    if db.technology_manifest(id, version).await.map_err(db_error)?.is_none() {
        let manifest = TechnologyManifest {
            descriptor: TechnologyDescriptor {
                id: id.into(),
                name: "Amperite".into(),
                version: version.into(),
                build_id: None,
                backend: BackendKind::Cuda,
                role: ComponentRole::Engine,
                supported_architectures: vec![GpuArchitecture::NvidiaSm { major: 8, minor: 6 }],
                supported_model_formats: vec!["basalt".into()],
                supported_quantizations: Vec::new(),
                supported_tasks: tasks.iter().map(|t| t.capability_id().to_owned()).collect(),
                supported_features: vec!["streaming".into(), "cancel".into()],
                supported_precisions: Vec::new(),
                min_driver_version: None,
                min_runtime_version: Some(pin("CFA4_AMPERITE_BUILD_CUDA_MIN").into()),
                supported_driver_access_modes: Vec::new(),
                license: Some("MIT".into()),
                blocker: None,
                known_limitations: vec![limit.into()],
                validation_evidence: Vec::new(),
            },
            project_url: pin("CFA4_AMPERITE_REPO").into(),
            attribution: "Amperite, MIT licence, upstream contributors".into(),
            source_commit: Some(version.into()),
            source_tag: None,
            dependencies: Vec::new(),
            integration_mode: IntegrationMode::SeparateProcess,
            security_status: SecurityStatus::Unknown,
            maintenance_status: MaintenanceStatus::Unknown,
        };
        db.put_technology_manifest(&manifest).await.map_err(db_error)?;
    }
    let known = db.validation_evidence(id, version).await.map_err(db_error)?;
    for card in cards {
        let (device_id, driver) = (Some(card.id.clone()), card.driver_version.clone());
        if known.iter().any(|e| e.device_id == device_id && e.driver_version == driver) {
            continue;
        }
        let evidence = ValidationEvidence {
            technology_id: id.into(),
            technology_version: version.into(),
            build_id: None,
            device_id,
            driver_version: driver,
            runtime_version: card.runtime_version.clone(),
            model_id: None,
            quantization: None,
            level: ValidationLevel::L0Metadata,
            status: TechnologyStatus::Discovered,
            verified_at_ms: None,
            notes: vec!["sm_86 card found by the hardware probe; not validated".into()],
        };
        db.put_validation_evidence(&evidence).await.map_err(db_error)?;
    }
    Ok(())
}

/// [`record_amperite`] as a start-up task; a failure is only reported on stderr.
pub async fn record_amperite_at_start(hardware: Arc<dyn HardwareProvider>, executable: PathBuf, tasks: Vec<InferenceTask>) {
    let done = async {
        let config = StoreConfig::load().map_err(|e| e.to_string())?;
        let db = open(&config).await?;
        let report = hardware.probe().await.map_err(|e| e.to_string())?;
        record_amperite(&db, &report.devices, &executable, &tasks).await
    };
    if let Err(e) = done.await {
        eprintln!("cfa4-ai-service: the amperite provider was not recorded: {e}");
    }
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
