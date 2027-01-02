//! MR-25.3: what the service records about the hardware, and what happens without a database.

use async_trait::async_trait;
use cfa4_ai_runtime_api::{DeviceKind, DeviceProfile, GpuArchitecture, HardwareDiscoveryError, HardwareProbeResult, HardwareProvider, InferenceTask, Vendor};
use cfa4_ai_service::database::{open, record_amperite, record_hardware};
use cfa4_store::{StoreConfig, testdb};

struct NvidiaOnly;

#[async_trait]
impl HardwareProvider for NvidiaOnly {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let mut card = DeviceProfile::empty("gpu-0".to_owned(), DeviceKind::Gpu, Vendor::Nvidia, "test card".to_owned());
        card.runtime_version = Some("13.0".to_owned());
        Ok(HardwareProbeResult { devices: vec![card], partial: false, errors: Vec::new() })
    }
}

#[tokio::test]
async fn an_unreachable_database_is_an_error_and_nothing_else() {
    // Port 1 on the loopback: nothing listens there.
    let config = StoreConfig { host: "127.0.0.1".into(), port: 1, connect_timeout_ms: 500, ..StoreConfig::default() };
    assert!(open(&config).await.is_err());
}

#[tokio::test]
async fn an_nvidia_only_machine_records_no_other_vendor_and_records_it_once() {
    let Some((db, _store)) = testdb::setup().await else { return };
    let ai = open(&db.config()).await.expect("open");
    assert_eq!(record_hardware(&ai, &NvidiaOnly).await.expect("record"), 2, "one runtime and one evidence record");
    assert_eq!(record_hardware(&ai, &NvidiaOnly).await.expect("again"), 0);
    let ids: Vec<String> = ai.technology_manifests().await.expect("list").into_iter().map(|m| m.descriptor.id).collect();
    assert_eq!(ids.len(), 1, "{ids:?}");
    assert!(!ids.iter().any(|id| id.contains("rocm") || id.contains("level-zero")), "{ids:?}");
}

#[tokio::test]
async fn amperite_is_recorded_only_for_sm_86_unvalidated_and_once() {
    let Some((db, _store)) = testdb::setup().await else { return };
    let ai = open(&db.config()).await.expect("open");
    let mut card = DeviceProfile::empty("gpu-0".to_owned(), DeviceKind::Gpu, Vendor::Nvidia, "test card".to_owned());
    card.uuid = Some("GPU-test".to_owned());
    card.is_available = true;
    card.compute.architecture = GpuArchitecture::NvidiaSm { major: 8, minor: 0 };
    let (binary, tasks) = (std::path::Path::new("/opt/basalt"), [InferenceTask::ChatCompletion]);
    record_amperite(&ai, std::slice::from_ref(&card), binary, &tasks).await.expect("no card");
    assert!(ai.runtime_provider("amperite").await.expect("read").is_none());

    card.compute.architecture = GpuArchitecture::NvidiaSm { major: 8, minor: 6 };
    for _ in 0..2 {
        record_amperite(&ai, std::slice::from_ref(&card), binary, &tasks).await.expect("record");
    }
    let row = ai.runtime_provider("amperite").await.expect("read").expect("row").provider;
    assert_eq!(row.status, "validation_pending");
    let manifests = ai.technology_manifests().await.expect("list");
    let d = &manifests.first().expect("one manifest").descriptor;
    assert_eq!((manifests.len(), d.id.as_str()), (1, "amperite"));
    let evidence = ai.validation_evidence("amperite", &d.version).await.expect("evidence");
    assert_eq!(evidence.len(), 1);
}
