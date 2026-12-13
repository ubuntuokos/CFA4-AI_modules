use serde_json::json;

use super::*;
use cfa4_store::testdb::{count, setup};

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn uuid(n: u32) -> String {
    format!("0190a000-0000-7000-8000-{n:012x}")
}

fn artifact(sha: &str, name: &str) -> Artifact {
    Artifact { sha256: sha.into(), file_name: name.into(), format: "onnx".into(), size_bytes: 10, precision: Some("fp16".into()), quantization: None }
}

fn model(n: u32, key: &str, files: Vec<Artifact>) -> NewModel {
    NewModel {
        id: uuid(n),
        key: key.into(),
        family: "whisper".into(),
        revision: "r1".into(),
        source_url: "https://huggingface.co/example/".into(),
        source_trust: "canonical".into(),
        source_status: "ok".into(),
        license: ModelLicense { weights: "Apache-2.0".into(), dataset: "unknown".into(), code: "MIT".into(), dependencies: "MIT".into() },
        vram_mib: Some(2048),
        ram_mib: None,
        state: "discovered".into(),
        artifacts: files,
    }
}

#[tokio::test]
async fn a_job_is_kept_per_task_and_a_reroute_keeps_the_project_versions() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let new =
        NewAiJob { id: uuid(1), task_id: "t-1".into(), capability: "asr".into(), implementation: "whisper".into(), route_decision: json!({"path": "gpu"}) };
    let job = ai.put_job(&new).await.expect("put");
    assert_eq!(job.route_decision, json!({"path": "gpu"}));
    assert_eq!(job.id, uuid(1));
    assert!(job.created_at > 1_700_000_000_000, "{}", job.created_at);
    assert!(ai.set_project_versions("t-1", Some("v3"), None).await.expect("versions"));
    assert!(ai.set_project_versions("t-1", None, Some("v4")).await.expect("versions"));
    assert!(!ai.set_project_versions("nope", Some("v1"), None).await.expect("versions"));
    let again = NewAiJob { id: uuid(2), route_decision: json!({"path": "cpu"}), ..new };
    let job = ai.put_job(&again).await.expect("re-route");
    assert_eq!(job.id, uuid(1), "the first id stays");
    assert_eq!(job.route_decision, json!({"path": "cpu"}));
    assert_eq!(job.preview_project_version.as_deref(), Some("v3"));
    assert_eq!(job.apply_project_version.as_deref(), Some("v4"));
    assert_eq!(ai.job_for_task("t-1").await.expect("get"), Some(job));
    assert_eq!(ai.job_for_task("t-2").await.expect("get"), None);
    assert_eq!(count(&store, "SELECT count(*) FROM ai.job").await, 1);
}

#[tokio::test]
async fn a_model_is_one_record_per_key_with_several_files_and_links_to_capabilities() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let first = ai.put_model(&model(1, "whisper/small", vec![artifact(SHA_A, "a.onnx"), artifact(SHA_B, "b.onnx")])).await.expect("put");
    assert_eq!(first.model.state, "discovered");
    assert_eq!(first.model.artifacts.len(), 2);
    let mut update = model(9, "whisper/small", vec![artifact(SHA_A, "a.onnx")]);
    update.state = "installed".into();
    let second = ai.put_model(&update).await.expect("update");
    assert_eq!(second.model.id, uuid(1), "same key, same record");
    assert_eq!(second.model.state, "installed");
    let read = ai.model_by_key("whisper/small").await.expect("get").expect("known");
    assert_eq!(read.model.artifacts, vec![artifact(SHA_A, "a.onnx")], "the files were replaced");
    assert_eq!(read.model.license.dataset, "unknown");
    assert_eq!(read.model.vram_mib, Some(2048));
    assert_eq!(ai.model_by_sha(SHA_A).await.expect("by sha").map(|m| m.model.key), Some("whisper/small".to_owned()));
    assert!(ai.model_by_sha(SHA_B).await.expect("gone").is_none());
    ai.put_model(&model(2, "other/model", vec![artifact(SHA_B, "b.onnx")])).await.expect("put b");
    assert!(ai.link_model_use("whisper/small", "asr").await.expect("link"));
    assert!(ai.link_model_use("whisper/small", "asr").await.expect("link twice"));
    assert!(ai.link_model_use("other/model", "asr").await.expect("link"));
    assert!(!ai.link_model_use("no/such", "asr").await.expect("unknown model"));
    assert_eq!(ai.models_for("asr").await.expect("list").len(), 2);
    assert!(ai.models_for("tts").await.expect("list").is_empty());
    assert!(ai.set_model_state("other/model", "quarantined").await.expect("state"));
    assert_eq!(ai.model_by_key("other/model").await.expect("get").expect("known").model.state, "quarantined");
    assert!(!ai.set_model_state("no/such", "removed").await.expect("unknown"));
    assert!(ai.set_model_state("other/model", "ready").await.is_err(), "a state of the old registry is refused");
}

#[tokio::test]
async fn stores_and_placements_survive_and_an_unmounted_store_stays() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let a = ai.put_store(&uuid(10), "/mnt/models", "big disk").await.expect("store");
    let again = ai.put_store(&uuid(11), "/mnt/models", "other label").await.expect("same root");
    assert_eq!((again.id.as_str(), again.label.as_str()), (uuid(10).as_str(), "big disk"), "the first record stays");
    let b = ai.put_store(&uuid(12), "/data/ai", "").await.expect("second");
    assert_eq!(ai.stores().await.expect("list").iter().map(|s| s.root.clone()).collect::<Vec<_>>(), vec!["/mnt/models", "/data/ai"]);
    assert!(ai.set_placement(SHA_A, &a.id).await.expect("place"));
    assert!(ai.set_placement(SHA_A, &a.id).await.expect("place twice"));
    assert!(ai.set_placement(SHA_A, &b.id).await.expect("second copy in another store"));
    assert!(!ai.set_placement(SHA_A, &uuid(99)).await.expect("unknown store"));
    assert_eq!(ai.placements(SHA_A).await.expect("where").len(), 2);
    assert!(ai.clear_placement(SHA_A, &a.id).await.expect("moved away"));
    assert!(!ai.clear_placement(SHA_A, &a.id).await.expect("already gone"));
    assert_eq!(ai.placements(SHA_A).await.expect("where"), vec![b.id.clone()]);
    assert!(ai.placements("short").await.is_err());
}

#[tokio::test]
async fn a_licence_acceptance_is_once_per_model_and_scoped_to_everywhere_or_a_project() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    assert!(!ai.license_accepted("whisper", SHA_A, "/p/a.fcproj").await.expect("check"));
    let first = ai.accept_license(&uuid(1), "whisper", SHA_A, "/p/a.fcproj", "non-commercial weights").await.expect("accept");
    let again = ai.accept_license(&uuid(2), "whisper", SHA_A, "/p/a.fcproj", "other text").await.expect("accept twice");
    assert_eq!(first, again, "the first acceptance stays");
    assert!(ai.license_accepted("whisper", SHA_A, "/p/a.fcproj").await.expect("check"));
    assert!(!ai.license_accepted("whisper", SHA_A, "/p/b.fcproj").await.expect("other project"));
    assert!(!ai.license_accepted("whisper", SHA_B, "/p/a.fcproj").await.expect("other weights"));
    ai.accept_license(&uuid(3), "whisper", SHA_B, "", "").await.expect("everywhere");
    assert!(ai.license_accepted("whisper", SHA_B, "/anything.fcproj").await.expect("everywhere"));
    assert_eq!(ai.revoke_license("whisper", SHA_B, "").await.expect("revoke"), 1);
    assert!(!ai.license_accepted("whisper", SHA_B, "/anything.fcproj").await.expect("revoked"));
}

#[tokio::test]
async fn hostile_input_is_an_error_not_a_panic_and_nothing_is_written() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let ok = NewAiJob { id: uuid(1), task_id: "t".into(), capability: "c".into(), implementation: "i".into(), route_decision: json!({}) };
    for bad in [
        NewAiJob { id: "not-a-uuid".into(), ..ok.clone() },
        NewAiJob { task_id: String::new(), ..ok.clone() },
        NewAiJob { capability: "x".repeat(129), ..ok.clone() },
        NewAiJob { implementation: "nul\0".into(), ..ok.clone() },
        NewAiJob { route_decision: json!({"big": "x".repeat(70_000)}), ..ok.clone() },
    ] {
        assert!(matches!(ai.put_job(&bad).await, Err(StoreError::Query { .. })), "{bad:?}");
    }
    assert!(ai.put_model(&model(1, "k", vec![artifact("NOT-A-HASH", "a.onnx")])).await.is_err());
    assert!(ai.put_model(&model(1, "k", vec![artifact(&"A".repeat(64), "a.onnx")])).await.is_err(), "upper case hex is refused");
    assert!(ai.put_model(&model(1, "k", vec![])).await.is_err(), "a model needs a file");
    let bad_format = Artifact { format: "exe".into(), ..artifact(SHA_A, "a.onnx") };
    assert!(ai.put_model(&model(1, "k", vec![bad_format])).await.is_err());
    let zero = Artifact { size_bytes: 0, ..artifact(SHA_A, "a.onnx") };
    assert!(ai.put_model(&model(1, "k", vec![zero])).await.is_err());
    let negative = NewModel { vram_mib: Some(-1), ..model(1, "k", vec![artifact(SHA_A, "a.onnx")]) };
    assert!(ai.put_model(&negative).await.is_err());
    let odd_trust = NewModel { source_trust: "trusted".into(), ..model(1, "k", vec![artifact(SHA_A, "a.onnx")]) };
    assert!(ai.put_model(&odd_trust).await.is_err());
    assert!(ai.model_by_sha("short").await.is_err());
    assert!(ai.accept_license("x", "i", SHA_A, "", "").await.is_err());
    assert_eq!(count(&store, "SELECT (SELECT count(*) FROM ai.job) + (SELECT count(*) FROM ai.model) + (SELECT count(*) FROM ai.model_artifact) + (SELECT count(*) FROM ai.license_acceptance)").await, 0);
}

#[tokio::test]
async fn the_ai_schema_migrates_back_and_forth() {
    let Some((_db, store)) = setup().await else { return };
    assert_eq!(count(&store, "SELECT count(*) FROM information_schema.tables WHERE table_schema = 'ai'").await, 7);
    assert_eq!(store.rollback("ai").await.expect("down to v1"), Some(2));
    assert_eq!(count(&store, "SELECT count(*) FROM information_schema.tables WHERE table_schema = 'ai'").await, 4);
    assert_eq!(store.rollback("ai").await.expect("down"), Some(1));
    assert_eq!(count(&store, "SELECT count(*) FROM pg_namespace WHERE nspname = 'ai'").await, 0);
    assert_eq!(store.rollback("ai").await.expect("nothing left"), None);
    assert_eq!(store.migrate().await.expect("up"), vec![("ai".to_owned(), 1), ("ai".to_owned(), 2)]);
    assert_eq!(count(&store, "SELECT count(*) FROM information_schema.tables WHERE table_schema = 'ai'").await, 7);
}

#[tokio::test]
async fn without_a_server_the_ai_store_reports_unavailable() {
    use cfa4_store::{ErrorCode, StoreConfig};
    let config = StoreConfig { host: "/nonexistent/cfa4-socket".into(), connect_timeout_ms: 200, ..StoreConfig::default() };
    assert!(matches!(Store::connect(&config).await, Err(StoreError::Unavailable { code: ErrorCode::DbServerMissing, .. })));
}
