//! MR-25.3: what the service records about the hardware, and what happens without a database.

use async_trait::async_trait;
use cfa4_ai_runtime_api::{DeviceKind, DeviceProfile, HardwareDiscoveryError, HardwareProbeResult, HardwareProvider, Vendor};
use cfa4_ai_service::database::{open, record_hardware};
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
