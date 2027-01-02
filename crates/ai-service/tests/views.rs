//! MR-13: the overview the editor's runtime views read, and removing cached files.

use async_trait::async_trait;
use cfa4_ai_runtime_api::{DecisionRecord, DeviceKind, DeviceProfile, HardwareDiscoveryError, HardwareProbeResult, HardwareProvider, Vendor};
use cfa4_ai_service::database::{open, record_hardware};
use cfa4_ai_service::views::{delete_cache_entry, limit_cache, overview};
use cfa4_ai_store::{AiStore, DecisionOutcome, NewEngineCacheEntry, OutcomeStatus};
use cfa4_store::testdb;

struct NvidiaOnly;

#[async_trait]
impl HardwareProvider for NvidiaOnly {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let mut card = DeviceProfile::empty("gpu-0".to_owned(), DeviceKind::Gpu, Vendor::Nvidia, "test card".to_owned());
        card.runtime_version = Some("13.0".to_owned());
        Ok(HardwareProbeResult { devices: vec![card], partial: false, errors: Vec::new() })
    }
}

async fn cache(ai: &AiStore, key: &str, path: &std::path::Path) {
    let entry = NewEngineCacheEntry {
        key_sha256: key.into(),
        model_id: "m1".into(),
        provider_id: "onnx-tensorrt".into(),
        device_arch: "ampere".into(),
        runtime_version: "1.23.0".into(),
        compiler_version: "10".into(),
        driver_version: "580".into(),
        precision: "fp32".into(),
        profile: "balanced".into(),
        artifact_path: path.to_string_lossy().into_owned(),
        artifact_sha256: "b".repeat(64),
        size_bytes: 4,
        compile_ms: 7,
    };
    ai.put_engine_cache(&entry).await.expect("cache entry");
}

#[tokio::test]
async fn the_overview_shows_the_runtime_the_cache_and_the_latest_decision_with_its_outcome() {
    let Some((db, _store)) = testdb::setup().await else { return };
    let ai = open(&db.config()).await.expect("open");
    record_hardware(&ai, &NvidiaOnly).await.expect("record");
    let decision = DecisionRecord {
        decision_id: "d1".into(),
        plan_id: "p1".into(),
        inputs: std::collections::BTreeMap::from([("device".into(), "gpu-0".into())]),
        chosen_backend: "onnxruntime-cuda@1".into(),
        rejected_candidates: Vec::new(),
        rationale: "only candidate".into(),
        timestamp_ms: 10,
    };
    ai.put_decision_record(&decision).await.expect("decision");
    let mut outcome = DecisionOutcome::new("d1", 1, OutcomeStatus::Failed);
    outcome.failure_class = Some("resource_rejected".into());
    ai.put_decision_outcome(&outcome).await.expect("outcome");

    let view = overview(&ai).await.expect("overview");
    let technology = &view["technologies"][0];
    assert_eq!(view["technologies"].as_array().map(Vec::len), Some(1), "{view}");
    // Discovered is not validated: nothing is offered for automatic selection.
    assert!(technology["matrix"].as_array().expect("matrix").iter().all(|row| row["approvedForAutoSelection"] == false), "{technology}");
    assert_eq!(view["decisions"][0]["outcomes"][0]["errorCode"], "resource_rejected");
    assert_eq!(view["cache"]["totalBytes"], 0);
}

#[tokio::test]
async fn a_cache_delete_removes_only_the_file_of_that_entry() {
    let Some((db, _store)) = testdb::setup().await else { return };
    let ai = open(&db.config()).await.expect("open");
    let root = tempfile::tempdir().expect("dir");
    let (ours, foreign) = ("a".repeat(64), "c".repeat(64));
    let file = root.path().join("nvidia").join(&ours).join("engine.bin");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("dirs");
    std::fs::write(&file, b"data").expect("write");
    let other = root.path().join("keep.txt");
    std::fs::write(&other, b"data").expect("write");
    cache(&ai, &ours, &file).await;
    cache(&ai, &foreign, &other).await;

    assert_eq!(overview(&ai).await.expect("overview")["cache"]["totalBytes"], 8);
    let removed = delete_cache_entry(&ai, &ours).await.expect("delete");
    assert_eq!((removed["removed"].as_u64(), removed["filesRemoved"].as_u64()), (Some(1), Some(1)));
    assert!(!file.exists());
    assert!(delete_cache_entry(&ai, &ours).await.is_err(), "already gone");

    // The other row names a file outside the cache layout: the row goes, the file stays.
    let removed = limit_cache(&ai, 0).await.expect("limit");
    assert_eq!((removed["removed"].as_u64(), removed["filesRemoved"].as_u64()), (Some(1), Some(0)));
    assert!(other.exists());
}
