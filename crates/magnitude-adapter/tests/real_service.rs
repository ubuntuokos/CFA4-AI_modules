//! Runs against the real pinned service. Skipped unless `CFA4_MAGNITUDE_INSTALLATION` names an
//! `installation.json` made by `scripts/dev/build-magnitude.sh` (no model, no network needed).

use std::{path::PathBuf, time::Duration};

use cfa4_ai_runtime_api::*;
use cfa4_magnitude_adapter::*;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn real_lifecycle_health_devices_and_honest_refusals() {
    let Some(inst) = std::env::var_os("CFA4_MAGNITUDE_INSTALLATION") else {
        eprintln!("skipped: CFA4_MAGNITUDE_INSTALLATION is not set");
        return;
    };
    let install = MagnitudeInstall {
        installation: PathBuf::from(inst),
        data_dir: std::env::temp_dir().join(format!("cfa4-adapter-real-{}", std::process::id())),
        upstream_revision: "4df9fb680431bff13e954a5ccfa5dddc2f5b8a7c".into(),
    };
    let factory = MagnitudeFactory::new(install);
    let probe = factory.probe().await.unwrap();
    assert!(probe.available, "{:?}", probe.incompatibilities);
    let cfg = RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu],
        default_device: None,
        max_parallel_jobs: 1,
        max_resident_models: 1,
        memory_reserve_percent: 10,
        allow_cpu_fallback: true,
        local_only: true,
        startup_timeout: Duration::from_secs(120),
        shutdown_timeout: Duration::from_secs(20),
    };
    let rt = factory.create(cfg.clone()).await.unwrap();
    let h = rt.start(cfg).await.unwrap();
    assert_eq!(h.state, RuntimeState::Ready);
    assert!(h.version.engine_abi.is_some());
    assert_eq!(rt.health().await.unwrap().state, RuntimeState::Ready);

    let devices = rt.enumerate_devices().await.unwrap();
    assert!(devices.iter().any(|d| d.backend == BackendKind::Cpu && d.is_available), "{devices:?}");

    // F3/F4 are not done: the adapter must refuse, never pretend.
    let r = rt.load_model(&"m".into(), None, CancellationToken::new()).await;
    assert!(matches!(r, Err(RuntimeError::AdapterIncompatible(_))));

    rt.shutdown().await.unwrap();
    // After shutdown there is no service: the adapter reports it, it does not hang.
    assert!(rt.enumerate_devices().await.is_err());
}
