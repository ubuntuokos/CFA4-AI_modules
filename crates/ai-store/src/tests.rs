use cfa4_ai_runtime_api::{
    BackendKind, BuildDependency, DriverAccessMode, GpuArchitecture, IntegrationMode, MaintenanceStatus, SecurityStatus, TechnologyDescriptor,
    TechnologyManifest, TechnologyStatus, ValidationEvidence, ValidationLevel,
};
use serde_json::json;

use cfa4_ai_runtime_api::{DecisionRecord, ExecutionMode, ExecutionPlan, IoStorageStrategy, KernelSelection};

use super::*;
use cfa4_store::testdb::{count, setup};

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn uuid(n: u32) -> String {
    format!("0190a000-0000-7000-8000-{n:012x}")
}

fn artifact(sha: &str, name: &str) -> Artifact {
    Artifact {
        sha256: sha.into(),
        file_name: name.into(),
        format: "onnx".into(),
        size_bytes: 10,
        precision: Some("fp16".into()),
        quantization: None,
        role: None,
        shard_no: None,
        inspection: None,
    }
}

fn model(n: u32, key: &str, files: Vec<Artifact>) -> NewModel {
    NewModel {
        behaviour: None,
        behaviour_source: None,
        base_model: None,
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

// CFA4-LOCALLY-UNCENSORED-ADAPTATION-001 LU-1: the label survives a re-import that says nothing.
#[tokio::test]
async fn the_behaviour_label_is_kept_and_the_user_can_set_it() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let plain = model(1, "org/m", vec![artifact(SHA_A, "a.onnx")]);
    let labelled = NewModel { behaviour: Some("refusal_modified".into()), behaviour_source: Some("publisher".into()), ..plain.clone() };
    ai.put_model(&labelled).await.expect("labelled");
    let kept = ai.put_model(&plain).await.expect("re-import");
    assert_eq!(kept.model.behaviour.as_deref(), Some("refusal_modified"));
    assert!(ai.set_model_behaviour("org/m", &plain.revision, "standard", "user", Some("org/base")).await.expect("set"));
    assert!(!ai.set_model_behaviour("org/other", &plain.revision, "standard", "user", None).await.expect("unknown model"));
    assert!(ai.set_model_behaviour("org/m", &plain.revision, "uncensored", "user", None).await.is_err());
    let found = ai.models().await.expect("models");
    let m = &found.first().expect("one").model;
    assert_eq!((m.behaviour.as_deref(), m.behaviour_source.as_deref(), m.base_model.as_deref()), (Some("standard"), Some("user"), Some("org/base")));
}

#[tokio::test]
async fn the_ai_schema_migrates_back_and_forth() {
    let Some((_db, store)) = setup().await else { return };
    let tables = "SELECT count(*) FROM information_schema.tables WHERE table_schema = 'ai'";
    // 26 tables of v13, plus policy_candidate, policy_event and the experience view of v15, plus
    // provider_consent and provider_usage_record of v16, plus surface of v18
    assert_eq!(count(&store, tables).await, 32);
    // SZ4c (v19) only widens a check.
    assert_eq!(store.rollback("ai").await.expect("down to v18"), Some(19));
    // AGUI-F3 (v18) only adds a table.
    assert_eq!(store.rollback("ai").await.expect("down to v17"), Some(18));
    // MR-26 (v17) only adds a column.
    assert_eq!(store.rollback("ai").await.expect("down to v16"), Some(17));
    assert_eq!(count(&store, tables).await, 31);
    assert_eq!(store.rollback("ai").await.expect("down to v15"), Some(16));
    assert_eq!(count(&store, tables).await, 29);
    assert_eq!(store.rollback("ai").await.expect("down to v14"), Some(15));
    assert_eq!(count(&store, tables).await, 26);
    // LU-1 (v14) only adds columns: the table count does not move.
    assert_eq!(store.rollback("ai").await.expect("down to v13"), Some(14));
    assert_eq!(count(&store, tables).await, 26);
    assert_eq!(store.rollback("ai").await.expect("down to v12"), Some(13));
    assert_eq!(count(&store, tables).await, 25);
    assert_eq!(store.rollback("ai").await.expect("down to v11"), Some(12));
    assert_eq!(count(&store, tables).await, 23);
    assert_eq!(store.rollback("ai").await.expect("down to v10"), Some(11));
    assert_eq!(count(&store, tables).await, 22);
    assert_eq!(store.rollback("ai").await.expect("down to v9"), Some(10));
    assert_eq!(count(&store, tables).await, 20);
    assert_eq!(store.rollback("ai").await.expect("down to v8"), Some(9));
    assert_eq!(count(&store, tables).await, 16);
    assert_eq!(store.rollback("ai").await.expect("down to v7"), Some(8));
    assert_eq!(count(&store, tables).await, 15);
    assert_eq!(store.rollback("ai").await.expect("down to v6"), Some(7));
    assert_eq!(count(&store, tables).await, 12);
    assert_eq!(store.rollback("ai").await.expect("down to v5"), Some(6));
    assert_eq!(store.rollback("ai").await.expect("down to v4"), Some(5));
    assert_eq!(count(&store, tables).await, 10);
    assert_eq!(store.rollback("ai").await.expect("down to v3"), Some(4));
    assert_eq!(count(&store, tables).await, 8);
    assert_eq!(store.rollback("ai").await.expect("down to v2"), Some(3));
    assert_eq!(count(&store, tables).await, 7);
    assert_eq!(store.rollback("ai").await.expect("down to v1"), Some(2));
    assert_eq!(count(&store, tables).await, 4);
    assert_eq!(store.rollback("ai").await.expect("down"), Some(1));
    assert_eq!(count(&store, "SELECT count(*) FROM pg_namespace WHERE nspname = 'ai'").await, 0);
    assert_eq!(store.rollback("ai").await.expect("nothing left"), None);
    assert_eq!(
        store.migrate().await.expect("up"),
        vec![
            ("ai".to_owned(), 1),
            ("ai".to_owned(), 2),
            ("ai".to_owned(), 3),
            ("ai".to_owned(), 4),
            ("ai".to_owned(), 5),
            ("ai".to_owned(), 6),
            ("ai".to_owned(), 7),
            ("ai".to_owned(), 8),
            ("ai".to_owned(), 9),
            ("ai".to_owned(), 10),
            ("ai".to_owned(), 11),
            ("ai".to_owned(), 12),
            ("ai".to_owned(), 13),
            ("ai".to_owned(), 14),
            ("ai".to_owned(), 15),
            ("ai".to_owned(), 16),
            ("ai".to_owned(), 17),
            ("ai".to_owned(), 18),
            ("ai".to_owned(), 19)
        ]
    );
    assert_eq!(count(&store, tables).await, 32);
}

#[tokio::test]
async fn revisions_are_separate_rows_the_event_log_is_append_only_and_a_link_survives_a_refresh() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    // F2-a: the key is `<id>@<revision>`; the column holds 128 + '@' + 128 (the Rust-side limit follows in F2-b)
    ai.put_model(&model(3, "m@r1", vec![artifact(SHA_B, "b.onnx")])).await.expect("revision one");
    let sha_c = "c".repeat(64);
    ai.put_model(&model(4, "m@r2", vec![artifact(&sha_c, "c.onnx")])).await.expect("revision two is a second row");
    assert_eq!(count(&store, "SELECT count(*) FROM ai.model WHERE model_key IN ('m@r1', 'm@r2')").await, 2);
    let c = cfa4_store::ext::client(&store).await.expect("client");
    c.batch_execute("UPDATE ai.model SET model_key = repeat('a', 257) WHERE model_key = 'm@r2'").await.expect("257 characters fit");
    assert!(c.batch_execute("UPDATE ai.model SET model_key = repeat('a', 258) WHERE model_key = repeat('a', 257)").await.is_err(), "258 do not");
    c.batch_execute("UPDATE ai.model SET model_key = 'm@r2' WHERE model_key = repeat('a', 257)").await.expect("back");
    // the event log has no UPDATE and no DELETE
    c.batch_execute("INSERT INTO ai.model_event (model_key, from_state, to_state, reason) VALUES ('m@r1', NULL, 'discovered', 't')").await.expect("append");
    assert!(c.batch_execute("UPDATE ai.model_event SET reason = 'x'").await.is_err());
    assert!(c.batch_execute("DELETE FROM ai.model_event").await.is_err());
    assert!(c.batch_execute("INSERT INTO ai.model_event (model_key, to_state) VALUES ('m@r1', 'running')").await.is_err(), "unknown state");
    assert_eq!(count(&store, "SELECT count(*) FROM ai.model_event").await, 3, "two first records and the appended row");
    // a link has no URL or hash and does not depend on the catalogue rows
    c.batch_execute(
        "INSERT INTO ai.provider_entry_model (provider, upstream_id, version, model_id) SELECT 'nvidia', 'x/y', '', id FROM ai.model WHERE model_key = 'm@r1'",
    )
    .await
    .expect("link");
    assert!(
        c.batch_execute(
            "INSERT INTO ai.provider_entry_model (provider, upstream_id, version, model_id) SELECT 'BAD', 'x', '', id FROM ai.model WHERE model_key = 'm@r1'"
        )
        .await
        .is_err()
    );
    // a verification keeps the claim and the measurement apart
    c.batch_execute("INSERT INTO ai.verification (model_id, sha256, kind, result, claimed, measured) SELECT model_id, sha256, 'hash', 'fail', NULL, 'bb' FROM ai.model_artifact WHERE file_name = 'b.onnx'").await.expect("verification");
    assert!(c.batch_execute("INSERT INTO ai.verification (model_id, kind, result) SELECT id, 'hash', 'maybe' FROM ai.model LIMIT 1").await.is_err());
}

#[tokio::test]
async fn a_step_and_an_audit_event_are_kept_once_and_a_bad_one_is_refused() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let task = job(&ai, 1).await;
    let step = json!({"number": 1, "observation": "o"});
    assert!(ai.put_job_step(&task, 1, &step).await.expect("first"));
    assert!(!ai.put_job_step(&task, 1, &json!({"number": 1, "observation": "other"})).await.expect("again"), "the first row stays");
    assert_eq!(ai.job_steps(&task).await.expect("steps"), vec![step]);
    assert!(ai.put_job_step(&task, 0, &json!({})).await.is_err(), "steps start at 1");
    assert!(ai.put_job_step("no-such-job", 1, &json!({})).await.is_err(), "a step needs its job");
    let first = json!({"seq": 0, "prev_hash": "", "action": "a", "hash": SHA_A});
    let second = json!({"seq": 1, "prev_hash": SHA_A, "action": "b", "hash": SHA_B});
    assert!(ai.put_job_audit(&task, &second).await.expect("second first"));
    assert!(ai.put_job_audit(&task, &first).await.expect("first second"));
    assert!(!ai.put_job_audit(&task, &first).await.expect("again"));
    assert_eq!(ai.job_audit(&task).await.expect("audit"), vec![first, second], "in seq order, whatever order they came in");
    assert!(ai.put_job_audit(&task, &json!({"seq": 2})).await.is_err(), "an event needs its hashes");
    assert!(ai.put_job_audit(&task, &json!({"seq": 2, "hash": "X", "prev_hash": ""})).await.is_err(), "the hash must be hex");
    assert_eq!(count(&store, "SELECT count(*) FROM ai.job_audit").await, 2);
}

fn execution_plan(version: u32, rationale: &str) -> ExecutionPlan {
    ExecutionPlan {
        schema_version: 1,
        plan_id: "plan-1".into(),
        plan_version: version,
        task_id: "task-1".into(),
        task_type: "text_generation".into(),
        model_id: Some("model-a".into()),
        media_asset_ids: Vec::new(),
        backend_id: "amperite".into(),
        backend_version: "0.1".into(),
        backend_build_id: Some("build-1".into()),
        selected_devices: vec!["gpu:uuid:a4000".into()],
        selected_device_roles: Vec::new(),
        display_protection_applied: false,
        execution_mode: ExecutionMode::SingleDevice,
        kernel_selection: KernelSelection { kernel: "amperite-fp16".into(), precision: "fp16".into(), quantization: None },
        vram_budget_bytes: Some(8 << 30),
        vram_breakdown: None,
        ram_budget_bytes: Some(16 << 30),
        pinned_ram_budget_bytes: Some(2 << 30),
        cache_policy: None,
        kv_cache_policy: None,
        cpu_threads: Some(8),
        io_storage_strategy: IoStorageStrategy::default(),
        estimated_ttft_ms: None,
        estimated_throughput: None,
        estimated_total_ms: None,
        quality_status: TechnologyStatus::FunctionValidated,
        fallback_plan: None,
        rationale: rationale.into(),
        requires_user_approval: false,
    }
}

fn decision(id: &str, plan_id: &str, timestamp_ms: u64, rationale: &str) -> DecisionRecord {
    DecisionRecord {
        decision_id: id.into(),
        plan_id: plan_id.into(),
        inputs: std::collections::BTreeMap::from([("task".into(), "text_generation".into()), ("device_id".into(), "gpu:uuid:a4000".into())]),
        chosen_backend: "amperite@0.1".into(),
        rejected_candidates: vec!["other on gpu:uuid:other: Experimental".into()],
        rationale: rationale.into(),
        timestamp_ms,
    }
}

#[tokio::test]
async fn execution_plans_and_decision_records_are_versioned_append_only_and_never_rewritten() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let first = execution_plan(1, "first plan");
    assert!(ai.put_execution_plan(&first).await.expect("first plan"));
    assert!(!ai.put_execution_plan(&first).await.expect("same plan again"), "an identical repeated record is a no-op");
    assert!(ai.put_execution_plan(&execution_plan(1, "changed")).await.is_err(), "a recorded revision is never rewritten");
    assert_eq!(ai.execution_plan("plan-1", 1).await.expect("read"), Some(first.clone()));
    assert_eq!(ai.execution_plan("plan-1", 2).await.expect("missing"), None);

    let second = execution_plan(2, "second plan");
    assert!(ai.put_execution_plan(&second).await.expect("second version"));
    assert_eq!(ai.execution_plans("plan-1").await.expect("versions"), vec![first.clone(), second.clone()]);
    assert_eq!(ai.latest_execution_plan("plan-1").await.expect("latest"), Some(second));
    assert_eq!(ai.execution_plans("plan-2").await.expect("unknown"), Vec::new());

    let later = decision("decision-2", "plan-1", 20, "second decision");
    let earlier = decision("decision-1", "plan-1", 10, "first decision");
    assert!(ai.put_decision_record(&later).await.expect("later"));
    assert!(ai.put_decision_record(&earlier).await.expect("earlier"));
    assert!(!ai.put_decision_record(&earlier).await.expect("same decision again"));
    assert!(ai.put_decision_record(&decision("decision-1", "plan-1", 10, "changed")).await.is_err(), "a decision is never rewritten");
    let newest: Vec<_> = ai.recent_decision_records(1).await.expect("recent").into_iter().map(|d| d.decision_id).collect();
    assert_eq!(newest, vec!["decision-2".to_owned()], "newest first, limited");
    assert_eq!(ai.decision_record("decision-1").await.expect("read"), Some(earlier.clone()));
    assert_eq!(ai.decision_record("nope").await.expect("missing"), None);
    assert_eq!(ai.decision_records("plan-1").await.expect("log"), vec![earlier, later], "decision-time order, not insertion order");
    assert!(ai.decision_records("plan-2").await.expect("no log").is_empty());

    // The database itself refuses UPDATE and DELETE on both append-only tables.
    let client = cfa4_store::ext::client(&store).await.expect("client");
    for sql in [
        "UPDATE ai.execution_plan SET plan = plan",
        "DELETE FROM ai.execution_plan",
        "UPDATE ai.decision_record SET record = record",
        "DELETE FROM ai.decision_record",
    ] {
        assert!(client.batch_execute(sql).await.is_err(), "{sql}");
    }
    assert_eq!(count(&store, "SELECT count(*) FROM ai.execution_plan").await, 2);
    assert_eq!(count(&store, "SELECT count(*) FROM ai.decision_record").await, 2);

    // Hostile input is refused before it reaches the database.
    let mut bad_version = execution_plan(0, "x");
    bad_version.plan_id = "unused".into();
    assert!(ai.put_execution_plan(&bad_version).await.is_err(), "version 0");
    let mut empty_plan = execution_plan(1, "x");
    empty_plan.plan_id = String::new();
    assert!(ai.put_execution_plan(&empty_plan).await.is_err(), "empty plan id");
    let mut huge_plan = execution_plan(1, &"x".repeat(300_000));
    huge_plan.plan_id = "huge".into();
    assert!(ai.put_execution_plan(&huge_plan).await.is_err(), "oversized plan");
    for bad in
        [decision("", "plan-1", 1, "x"), decision("d", "", 1, "x"), decision("d", "plan-1", 1, &"x".repeat(5000)), decision("d", "plan-1", u64::MAX, "x")]
    {
        assert!(matches!(ai.put_decision_record(&bad).await, Err(StoreError::Query { .. })), "{bad:?}");
    }
    let mut huge_record = decision("d", "plan-1", 1, "x");
    huge_record.inputs.insert("huge".into(), "x".repeat(300_000));
    assert!(ai.put_decision_record(&huge_record).await.is_err(), "oversized decision record");
    assert_eq!(count(&store, "SELECT count(*) FROM ai.execution_plan").await, 2);
    assert_eq!(count(&store, "SELECT count(*) FROM ai.decision_record").await, 2);
}

async fn job(ai: &AiStore, n: u32) -> String {
    let task = format!("t-{n}");
    let new = NewAiJob { id: uuid(n), task_id: task.clone(), capability: "asr".into(), implementation: "whisper".into(), route_decision: json!({}) };
    ai.put_job(&new).await.expect("put");
    task
}

#[test]
fn the_phase_table_is_the_documented_one() {
    let allowed = [
        ("pending", "preparing_model"),
        ("pending", "cancelled"),
        ("pending", "failed"),
        ("preparing_model", "loading"),
        ("preparing_model", "failed"),
        ("preparing_model", "cancelled"),
        ("loading", "running"),
        ("loading", "failed"),
        ("loading", "cancelled"),
        ("running", "finishing"),
        ("running", "failed"),
        ("running", "cancelled"),
        ("finishing", "succeeded"),
        ("finishing", "failed"),
        ("finishing", "cancelled"),
    ];
    for from in JOB_PHASES {
        for to in JOB_PHASES {
            assert_eq!(phase_follows(from, to), allowed.contains(&(from, to)), "{from} -> {to}");
        }
    }
}

#[tokio::test]
async fn every_phase_change_of_a_job_is_in_the_database() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let task = job(&ai, 1).await;
    assert!(ai.set_job_profile(&task, "final", SHA_A).await.expect("profile"));
    let st = ai.job_state(&task).await.expect("state").expect("job");
    assert_eq!((st.class.as_str(), st.phase.as_str(), st.attempts, st.cache_key.as_deref()), ("final", "pending", 1, Some(SHA_A)));
    let mut from = "pending";
    for to in ["preparing_model", "loading", "running", "finishing", "succeeded"] {
        let PhaseResult::Changed(s) = ai.advance_phase(&task, from, to, None).await.expect("advance") else { panic!("not changed at {to}") };
        assert_eq!(s.phase, to);
        from = to;
    }
    let history = ai.phase_history(&task).await.expect("history");
    let names: Vec<(&str, &str)> = history.iter().map(|r| (r.from.as_str(), r.to.as_str())).collect();
    assert_eq!(
        names,
        vec![("pending", "preparing_model"), ("preparing_model", "loading"), ("loading", "running"), ("running", "finishing"), ("finishing", "succeeded")]
    );
    assert_eq!(history.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![1, 2, 3, 4, 5]);
    // a terminal phase has no successor
    assert!(ai.advance_phase(&task, "succeeded", "running", None).await.is_err());
    assert_eq!(count(&store, "SELECT count(*) FROM ai.job_phase").await, 5);
}

#[tokio::test]
async fn a_failure_needs_its_kind_and_a_stale_or_missing_job_is_left_alone() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let task = job(&ai, 1).await;
    assert!(ai.advance_phase(&task, "pending", "failed", None).await.is_err(), "failed needs a kind");
    assert!(ai.advance_phase(&task, "pending", "preparing_model", Some("timeout")).await.is_err(), "a kind only with failed");
    assert!(ai.advance_phase(&task, "pending", "failed", Some("not_a_kind")).await.is_err());
    assert!(ai.advance_phase(&task, "pending", "running", None).await.is_err(), "a phase may not be skipped");
    assert!(ai.advance_phase(&task, "bogus", "running", None).await.is_err());
    assert_eq!(ai.advance_phase(&task, "loading", "running", None).await.expect("stale"), PhaseResult::Stale { current: "pending".into() });
    assert_eq!(ai.advance_phase("nope", "pending", "preparing_model", None).await.expect("no job"), PhaseResult::NoJob);
    assert_eq!(count(&store, "SELECT count(*) FROM ai.job_phase").await, 0, "a refused change leaves no trace");
    let PhaseResult::Changed(s) = ai.advance_phase(&task, "pending", "failed", Some("out_of_memory")).await.expect("fail") else { panic!("not changed") };
    assert_eq!((s.phase.as_str(), s.failure.as_deref()), ("failed", Some("out_of_memory")));
    // the database itself refuses a failure without the phase
    let admin = store.clone();
    let client = cfa4_store::ext::client(&admin).await.expect("client");
    assert!(client.execute("UPDATE ai.job SET failure = 'timeout' WHERE task_id = $1", &[&"t-1"]).await.is_ok(), "failed + any kind is allowed");
    assert!(client.execute("UPDATE ai.job SET phase = 'running' WHERE task_id = $1", &[&"t-1"]).await.is_err(), "a running job with a failure is refused");
}

#[tokio::test]
async fn two_supervisors_cannot_both_move_a_job() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let task = job(&ai, 1).await;
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let (ai, task) = (ai.clone(), task.clone());
        set.spawn(async move { ai.advance_phase(&task, "pending", "preparing_model", None).await.expect("advance") });
    }
    let (mut changed, mut stale) = (0, 0);
    while let Some(r) = set.join_next().await {
        match r.expect("join") {
            PhaseResult::Changed(_) => changed += 1,
            PhaseResult::Stale { .. } => stale += 1,
            PhaseResult::NoJob => panic!("job vanished"),
        }
    }
    assert_eq!((changed, stale), (1, 7));
    assert_eq!(count(&store, "SELECT count(*) FROM ai.job_phase").await, 1);
}

#[tokio::test]
async fn a_failed_job_restarts_a_bounded_number_of_times_and_the_history_keeps_every_attempt() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let task = job(&ai, 1).await;
    assert_eq!(ai.restart_job(&task, 3).await.expect("not failed"), PhaseResult::Stale { current: "pending".into() });
    for attempt in 1..=2 {
        ai.advance_phase(&task, "pending", "failed", Some("worker_crash")).await.expect("fail");
        let PhaseResult::Changed(s) = ai.restart_job(&task, 3).await.expect("restart") else { panic!("not restarted") };
        assert_eq!((s.phase.as_str(), s.attempts, s.failure), ("pending", attempt + 1, None));
    }
    ai.advance_phase(&task, "pending", "failed", Some("worker_crash")).await.expect("fail");
    assert!(ai.restart_job(&task, 3).await.is_err(), "the third attempt was the last");
    assert!(ai.restart_job(&task, 0).await.is_err());
    assert_eq!(ai.restart_job("nope", 3).await.expect("no job"), PhaseResult::NoJob);
    let history = ai.phase_history(&task).await.expect("history");
    assert_eq!(history.len(), 5);
    assert_eq!(history.last().map(|r| (r.from.as_str(), r.to.as_str())), Some(("pending", "failed")));
    assert_eq!(history.iter().filter(|r| r.to == "pending").count(), 2);
}

#[tokio::test]
async fn without_a_server_the_ai_store_reports_unavailable() {
    use cfa4_store::{ErrorCode, StoreConfig};
    let config = StoreConfig { host: "/nonexistent/cfa4-socket".into(), connect_timeout_ms: 200, ..StoreConfig::default() };
    assert!(matches!(Store::connect(&config).await, Err(StoreError::Unavailable { code: ErrorCode::DbServerMissing, .. })));
}

fn catalog_entry(id: &str, version: &str) -> CatalogEntryRow {
    CatalogEntryRow {
        upstream_id: id.into(),
        version: version.into(),
        display_name: "Sample".into(),
        doc_url: Some("https://example.org/docs".into()),
        modalities: vec!["audio".into()],
        tasks: vec!["asr".into()],
        languages: None,
        context_tokens: None,
        license_id: None,
        license_terms_url: None,
        asserted: json!({"min_vram_mib": "4096"}),
        checked_at: 1_796_112_000,
        source_sha256: SHA_A.into(),
    }
}

fn catalog(entries: Vec<CatalogEntryRow>) -> NewCatalog {
    NewCatalog { provider: "nvidia_build".into(), snapshot_sha256: SHA_A.into(), generated_at: 1_796_112_000, imported_at: 1_796_200_000, entries }
}

#[tokio::test]
async fn a_catalogue_import_replaces_the_providers_entries_in_one_step_and_keeps_unknowns_null() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    assert!(ai.catalog_info("nvidia_build").await.expect("info").is_none());
    let n =
        ai.put_catalog(&catalog(vec![catalog_entry("example/a", "1"), catalog_entry("example/a", ""), catalog_entry("example/b", "2")])).await.expect("put");
    assert_eq!(n, 3);
    let info = ai.catalog_info("nvidia_build").await.expect("info").expect("known");
    assert!(info.enabled && info.entry_count == 3 && info.snapshot_sha256.as_deref() == Some(SHA_A));
    let rows = ai.catalog_entries("nvidia_build").await.expect("entries");
    assert_eq!(rows.len(), 3);
    assert!(rows[0].languages.is_none() && rows[0].context_tokens.is_none() && rows[0].license_id.is_none(), "unknown stays NULL");
    assert_eq!(rows[0].version, "", "no version sorts first");
    // a second import replaces, never adds
    ai.put_catalog(&catalog(vec![catalog_entry("example/c", "9")])).await.expect("replace");
    let rows = ai.catalog_entries("nvidia_build").await.expect("entries");
    assert_eq!(rows.iter().map(|r| r.upstream_id.as_str()).collect::<Vec<_>>(), vec!["example/c"]);
    // a bad import leaves the old catalogue alone
    let mut bad = catalog(vec![catalog_entry("example/d", "1")]);
    bad.entries[0].source_sha256 = "nope".into();
    assert!(ai.put_catalog(&bad).await.is_err());
    let mut dup = catalog(vec![catalog_entry("example/d", "1"), catalog_entry("example/d", "1")]);
    dup.snapshot_sha256 = SHA_B.into();
    assert!(ai.put_catalog(&dup).await.is_err(), "the same id and version twice is refused by the key");
    assert_eq!(ai.catalog_entries("nvidia_build").await.expect("entries").len(), 1);
    assert_eq!(
        ai.catalog_info("nvidia_build").await.expect("info").expect("known").snapshot_sha256.as_deref(),
        Some(SHA_A),
        "the failed import did not change the header"
    );
    // a catalogue entry is not a model: ai.model is untouched
    assert_eq!(count(&store, "SELECT count(*) FROM ai.model").await, 0);
}

#[tokio::test]
async fn catalogue_inputs_are_checked_before_the_database() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let mut c = catalog(vec![catalog_entry("example/a", "1")]);
    c.entries[0].asserted = json!(["not", "an", "object"]);
    assert!(ai.put_catalog(&c).await.is_err());
    let mut c = catalog(vec![catalog_entry("example/a", "1")]);
    c.entries[0].context_tokens = Some(-1);
    assert!(ai.put_catalog(&c).await.is_err());
    let mut c = catalog(vec![catalog_entry("example/a", "1")]);
    c.provider = String::new();
    assert!(ai.put_catalog(&c).await.is_err());
    assert!(ai.catalog_info("nvidia_build").await.expect("info").is_none(), "nothing was written");
}

#[tokio::test]
async fn revisions_are_rows_of_their_own_and_a_state_change_follows_the_machine_and_leaves_an_event() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    assert_eq!((store_key("m", "r1"), store_key("m", "")), ("m@r1".to_owned(), "m".to_owned()));
    assert_eq!((split_store_key("m@r1"), split_store_key("m")), (("m", Some("r1")), ("m", None)));
    let rev = |n: u32, id: &str, revision: &str, sha: &str| NewModel { revision: revision.into(), ..model(n, id, vec![artifact(sha, "w.onnx")]) };
    let sha = |c: char| c.to_string().repeat(64);
    ai.put_model_revision(&rev(1, "m", "r1", &sha('a'))).await.expect("r1");
    ai.put_model_revision(&rev(2, "m", "r2", &sha('b'))).await.expect("r2 is a second row");
    ai.put_model_revision(&rev(3, "m-b", "r1", &sha('c'))).await.expect("another id that starts with the same letters");
    let all = ai.models_by_id("m").await.expect("by id");
    assert_eq!(all.iter().map(|m| m.model.key.as_str()).collect::<Vec<_>>(), ["m@r1", "m@r2"], "no other id, no overwrite");
    assert!(ai.models_by_id("zzz").await.expect("none").is_empty());
    // the longest key fits through the Rust side too
    let (id, r) = ("a".repeat(128), "r".repeat(128));
    ai.put_model_revision(&rev(4, &id, &r, &sha('d'))).await.expect("128 + @ + 128");
    assert!(ai.put_model_revision(&rev(5, "x@y", "r1", &sha('e'))).await.is_err(), "an id never holds `@`");
    // D4: discovered -> installable is allowed, discovered -> installed is not
    assert!(ai.transition_model("m@r1", "installable", "user looked").await.expect("allowed"));
    assert!(ai.transition_model("m@r1", "installed", "skip").await.is_err(), "not along the machine");
    assert!(ai.transition_model("m@r1", "running", "x").await.is_err(), "unknown state");
    assert!(!ai.transition_model("nope@r1", "installable", "").await.expect("unknown model"));
    assert_eq!(ai.model_by_key("m@r1").await.expect("by key").expect("there").model.state, "installable");
    assert_eq!(ai.model_by_key("m@r2").await.expect("by key").expect("there").model.state, "discovered", "the other revision is untouched");
    ai.transition_model("m@r1", "approved", "").await.expect("next");
    let ev = ai.model_events("m@r1").await.expect("events");
    assert_eq!(
        ev.iter().map(|e| (e.from_state.as_deref(), e.to_state.as_str())).collect::<Vec<_>>(),
        [(None, "discovered"), (Some("discovered"), "installable"), (Some("installable"), "approved")]
    );
    assert_eq!(ev[1].reason, "user looked");
    assert_eq!(ai.model_events("m@r2").await.expect("events").len(), 1, "a refused change leaves no event");
    // writing the same record again changes nothing; a new state is an event
    ai.put_model_revision(&rev(2, "m", "r2", &sha('b'))).await.expect("same");
    ai.put_model_revision(&NewModel { state: "installed".into(), ..rev(2, "m", "r2", &sha('b')) }).await.expect("new state");
    let last = ai.model_events("m@r2").await.expect("events").pop().expect("an event");
    assert_eq!((last.from_state.as_deref(), last.to_state.as_str()), (Some("discovered"), "installed"));
    assert_eq!(ai.model_events("m@r2").await.expect("events").len(), 2);
}

fn runtime_provider(id: &str) -> NewRuntimeProvider {
    NewRuntimeProvider {
        provider_id: id.into(),
        display_name: "llama.cpp worker".into(),
        kind: "llama_cpp".into(),
        crate_name: Some("cfa4-llm-worker".into()),
        binary: None,
        process_command: None,
        version: String::new(),
        manifest_sha256: None,
        tasks: vec!["text_generation".into()],
        formats: vec!["gguf".into()],
        devices: vec!["cuda".into(), "cpu".into()],
        license_id: Some("MIT".into()),
        limitations: String::new(),
        status: "discovered".into(),
        enabled: false,
    }
}

#[tokio::test]
async fn a_runtime_provider_is_one_row_per_id_and_unknowns_stay_empty() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    assert!(ai.runtime_provider("llm-llamacpp").await.expect("get").is_none());
    assert!(ai.runtime_providers().await.expect("list").is_empty());
    let first = ai.put_runtime_provider(&runtime_provider("llm-llamacpp")).await.expect("put");
    assert_eq!(first.provider.status, "discovered");
    assert!(!first.provider.enabled);
    assert_eq!(first.provider.version, "", "unknown version stays empty");
    assert!(first.provider.binary.is_none() && first.provider.manifest_sha256.is_none());
    assert!(first.updated_at > 1_700_000_000_000, "{}", first.updated_at);
    let mut update = runtime_provider("llm-llamacpp");
    update.status = "validated".into();
    update.enabled = true;
    update.version = "b4567".into();
    let second = ai.put_runtime_provider(&update).await.expect("update");
    assert_eq!(second.provider, update, "the same id is one row, replaced");
    ai.put_runtime_provider(&runtime_provider("mock")).await.expect("second");
    let all = ai.runtime_providers().await.expect("list");
    assert_eq!(all.iter().map(|p| p.provider.provider_id.as_str()).collect::<Vec<_>>(), vec!["llm-llamacpp", "mock"]);
    assert_eq!(count(&store, "SELECT count(*) FROM ai.runtime_provider").await, 2);
    assert!(ai.set_runtime_provider_state("mock", "experimental", true).await.expect("state"));
    let mock = ai.runtime_provider("mock").await.expect("get").expect("there");
    assert_eq!((mock.provider.status.as_str(), mock.provider.enabled), ("experimental", true));
    assert!(!ai.set_runtime_provider_state("nope", "experimental", true).await.expect("unknown"));
    assert!(ai.set_runtime_provider_state("mock", "running", true).await.is_err(), "an unknown status is refused");
    // the catalogue of models is a separate table: a runtime provider is not a catalogue entry
    assert_eq!(count(&store, "SELECT count(*) FROM ai.provider_catalog").await, 0);
    // the column behind the `binary` field is `binary_path`: `binary` is a keyword in PostgreSQL
    let mut with_binary = runtime_provider("llm-binary");
    with_binary.binary = Some("/usr/local/bin/llama-server".into());
    let stored = ai.put_runtime_provider(&with_binary).await.expect("with binary");
    assert_eq!(stored.provider.binary.as_deref(), Some("/usr/local/bin/llama-server"));
}

#[tokio::test]
async fn runtime_provider_inputs_are_checked_before_the_database() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let mut bad = runtime_provider("Upper");
    assert!(ai.put_runtime_provider(&bad).await.is_err(), "an id is lowercase");
    bad = runtime_provider("-dash");
    assert!(ai.put_runtime_provider(&bad).await.is_err(), "an id starts with a letter");
    bad = runtime_provider(&"a".repeat(65));
    assert!(ai.put_runtime_provider(&bad).await.is_err(), "an id is at most 64 characters");
    let mut bad = runtime_provider("llm-llamacpp");
    bad.status = "running".into();
    assert!(ai.put_runtime_provider(&bad).await.is_err(), "an unknown status is refused");
    let mut bad = runtime_provider("llm-llamacpp");
    bad.manifest_sha256 = Some("nope".into());
    assert!(ai.put_runtime_provider(&bad).await.is_err());
    let mut bad = runtime_provider("llm-llamacpp");
    bad.tasks = vec!["x".repeat(65)];
    assert!(ai.put_runtime_provider(&bad).await.is_err());
    let mut bad = runtime_provider("llm-llamacpp");
    bad.formats = vec!["gguf".into(); 65];
    assert!(ai.put_runtime_provider(&bad).await.is_err(), "at most 64 names");
    let mut bad = runtime_provider("llm-llamacpp");
    bad.display_name = String::new();
    assert!(ai.put_runtime_provider(&bad).await.is_err());
    assert!(ai.runtime_providers().await.expect("list").is_empty(), "nothing was written");
    assert!(ai.runtime_provider("Upper").await.is_err());
}

fn technology_manifest_fixture() -> TechnologyManifest {
    TechnologyManifest {
        descriptor: TechnologyDescriptor {
            id: "amperite".into(),
            name: "Amperite".into(),
            version: "0.1.0".into(),
            build_id: Some("build-1".into()),
            backend: BackendKind::Cuda,
            supported_architectures: vec![GpuArchitecture::NvidiaSm { major: 8, minor: 6 }],
            supported_model_formats: vec!["basalt".into()],
            supported_quantizations: vec!["q4_k_m".into()],
            supported_tasks: vec!["text_generation".into()],
            supported_features: vec!["streaming".into(), "cancel".into()],
            supported_precisions: vec!["fp32".into(), "fp16".into()],
            min_driver_version: Some("620.73.04".into()),
            min_runtime_version: Some("13.0".into()),
            supported_driver_access_modes: vec![DriverAccessMode::Native],
            license: Some("MIT".into()),
            role: cfa4_ai_runtime_api::ComponentRole::Engine,
            blocker: None,
            known_limitations: vec!["sm_86 only".into()],
            validation_evidence: Vec::new(),
        },
        project_url: "https://github.com/Artiik373/amperite".into(),
        attribution: "MIT licence, upstream contributors".into(),
        source_commit: Some("d2ca4822fa15ed06edae5f5594592d633c216cfa".into()),
        source_tag: None,
        dependencies: vec![BuildDependency {
            name: "cuda".into(),
            version: Some("13.0".into()),
            license: Some("NVIDIA CUDA EULA".into()),
            source_url: Some("https://docs.nvidia.com/cuda/eula/".into()),
        }],
        integration_mode: IntegrationMode::Adapter,
        security_status: SecurityStatus::Reviewed,
        maintenance_status: MaintenanceStatus::Active,
    }
}

fn technology_evidence(status: TechnologyStatus, level: ValidationLevel) -> ValidationEvidence {
    ValidationEvidence {
        technology_id: "amperite".into(),
        technology_version: "0.1.0".into(),
        build_id: Some("build-1".into()),
        device_id: Some("gpu:nvidia:uuid-1".into()),
        driver_version: Some("620.73.04".into()),
        runtime_version: Some("13.4".into()),
        model_id: Some("qwen/example".into()),
        quantization: Some("q4".into()),
        level,
        status,
        verified_at_ms: Some(1_700_000_000_000),
        notes: Vec::new(),
    }
}

const VALIDATION_CHAIN: [(TechnologyStatus, ValidationLevel); 10] = [
    (TechnologyStatus::Discovered, ValidationLevel::L0Metadata),
    (TechnologyStatus::LicenseReviewed, ValidationLevel::L0Metadata),
    (TechnologyStatus::SourceReviewed, ValidationLevel::L0Metadata),
    (TechnologyStatus::BuildValidated, ValidationLevel::L1Build),
    (TechnologyStatus::DeviceValidated, ValidationLevel::L2DeviceSmoke),
    (TechnologyStatus::FunctionValidated, ValidationLevel::L3Functional),
    (TechnologyStatus::QualityValidated, ValidationLevel::L4Quality),
    (TechnologyStatus::PerformanceValidated, ValidationLevel::L5Performance),
    (TechnologyStatus::StabilityValidated, ValidationLevel::L6Stability),
    (TechnologyStatus::ApprovedForAutoSelection, ValidationLevel::L6Stability),
];

#[tokio::test]
async fn a_technology_manifest_round_trips_updates_keep_evidence_and_refuse_inline_evidence() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let manifest = technology_manifest_fixture();
    let saved = ai.put_technology_manifest(&manifest).await.expect("put");
    assert_eq!(saved, manifest);
    let read = ai.technology_manifest("amperite", "0.1.0").await.expect("get").expect("known");
    assert_eq!(read, manifest);
    assert_eq!(ai.technology_manifests().await.expect("list"), vec![manifest.clone()]);

    let mut inline = manifest.clone();
    inline.descriptor.validation_evidence.push(technology_evidence(TechnologyStatus::Discovered, ValidationLevel::L0Metadata));
    assert!(ai.put_technology_manifest(&inline).await.is_err(), "inline evidence must not bypass the evidence API");
    assert_eq!(ai.technology_manifest("amperite", "0.1.0").await.expect("get").expect("known"), manifest);

    let evidence = technology_evidence(TechnologyStatus::Discovered, ValidationLevel::L0Metadata);
    let cell = ai.put_validation_evidence(&evidence).await.expect("evidence").expect("device cell");
    assert_eq!(cell.status, TechnologyStatus::Discovered);
    assert!(!cell.approved_for_auto_selection);

    let mut updated = manifest.clone();
    updated.descriptor.name = "Amperite Local Build".into();
    updated.maintenance_status = MaintenanceStatus::Maintenance;
    updated.dependencies.push(BuildDependency {
        name: "cuda".into(),
        version: Some("13.4".into()),
        license: Some("NVIDIA CUDA EULA".into()),
        source_url: None,
    });
    // The dependency name is unique per manifest, so a duplicate is refused before any write.
    assert!(ai.put_technology_manifest(&updated).await.is_err());
    updated.dependencies.pop();
    updated.dependencies[0].version = Some("13.4".into());
    let saved = ai.put_technology_manifest(&updated).await.expect("update");
    assert_eq!(saved.descriptor.name, "Amperite Local Build");
    assert_eq!(saved.maintenance_status, MaintenanceStatus::Maintenance);
    assert_eq!(saved.dependencies[0].version.as_deref(), Some("13.4"));
    assert_eq!(saved.descriptor.validation_evidence, vec![evidence], "updating metadata keeps validation evidence");

    let mut changed_build = saved.clone();
    changed_build.descriptor.build_id = Some("build-2".into());
    assert!(ai.put_technology_manifest(&changed_build).await.is_err(), "evidence-bound build cannot silently change");
    assert_eq!(ai.technology_manifest("amperite", "0.1.0").await.expect("get").expect("known").descriptor.build_id.as_deref(), Some("build-1"));

    let mut blocked_manifest = saved.clone();
    blocked_manifest.security_status = SecurityStatus::Blocked;
    blocked_manifest.descriptor.blocker = Some(cfa4_ai_runtime_api::TechnologyBlocker {
        kind: cfa4_ai_runtime_api::BlockerKind::License,
        reason: "licence review failed".into(),
        evidence: vec!["audit §4".into()],
    });
    ai.put_technology_manifest(&blocked_manifest).await.expect("block manifest");
    let stored = ai.technology_manifest("amperite", "0.1.0").await.expect("get").expect("known");
    assert_eq!(stored.descriptor.blocker, blocked_manifest.descriptor.blocker, "the structured blocker round-trips");
    let mut library = saved.clone();
    library.descriptor.role = cfa4_ai_runtime_api::ComponentRole::Library;
    ai.put_technology_manifest(&library).await.expect("library role");
    assert_eq!(ai.technology_manifest("amperite", "0.1.0").await.expect("get").expect("known").descriptor.role, cfa4_ai_runtime_api::ComponentRole::Library);
    ai.put_technology_manifest(&blocked_manifest).await.expect("block manifest again");
    let matrix = ai.compatibility_matrix("amperite", "0.1.0").await.expect("matrix");
    assert_eq!(matrix.len(), 1);
    assert_eq!(matrix[0].status, TechnologyStatus::Blocked);
    assert!(!matrix[0].approved_for_auto_selection);
    assert!(!matrix[0].is_auto_selectable());
    assert!(matrix[0].reason.contains("manifest blocked"));
    let mut unblocked_manifest = saved.clone();
    unblocked_manifest.descriptor.blocker = None;
    ai.put_technology_manifest(&unblocked_manifest).await.expect("unblock manifest");
    let matrix = ai.compatibility_matrix("amperite", "0.1.0").await.expect("matrix");
    assert_eq!(matrix[0].status, TechnologyStatus::Discovered);
}

#[tokio::test]
async fn validation_evidence_follows_the_mandatory_chain_and_approves_only_exact_l6_evidence() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    ai.put_technology_manifest(&technology_manifest_fixture()).await.expect("manifest");

    // The chain must start at Discovered, not skip ahead.
    let early = technology_evidence(TechnologyStatus::DeviceValidated, ValidationLevel::L2DeviceSmoke);
    assert!(ai.put_validation_evidence(&early).await.is_err());
    assert_eq!(count(&store, "SELECT count(*) FROM ai.validation_evidence").await, 0);

    for (index, (status, level)) in VALIDATION_CHAIN.iter().enumerate() {
        let evidence = technology_evidence(*status, *level);
        let cell = ai.put_validation_evidence(&evidence).await.expect("chain step").expect("device cell");
        assert_eq!(cell.status, *status, "step {index}");
        assert_eq!(cell.validation_level, Some(*level));
        assert_eq!(cell.matched_evidence.as_ref(), Some(&evidence));
        let approved = *status == TechnologyStatus::ApprovedForAutoSelection;
        assert_eq!(cell.approved_for_auto_selection, approved, "step {index}");
        assert_eq!(cell.is_auto_selectable(), approved, "step {index}");
        if index == 0 {
            // Repeating the identical evidence is idempotent.
            let again = ai.put_validation_evidence(&evidence).await.expect("again").expect("cell");
            assert_eq!(again, cell);
        }
    }
    assert_eq!(count(&store, "SELECT count(*) FROM ai.validation_evidence").await, VALIDATION_CHAIN.len() as i64);
    let matrix = ai.compatibility_matrix("amperite", "0.1.0").await.expect("matrix");
    assert_eq!(matrix.len(), 1, "one exact context cell");
    assert!(matrix[0].is_auto_selectable());

    // A skip in the chain is refused, as is a regression.
    let other = ValidationEvidence { device_id: Some("gpu:nvidia:uuid-2".into()), ..technology_evidence(VALIDATION_CHAIN[0].0, VALIDATION_CHAIN[0].1) };
    ai.put_validation_evidence(&other).await.expect("other starts");
    let skipped = ValidationEvidence { device_id: Some("gpu:nvidia:uuid-2".into()), ..early.clone() };
    assert!(ai.put_validation_evidence(&skipped).await.is_err(), "skip refused");
    let regression = ValidationEvidence {
        device_id: Some("gpu:nvidia:uuid-1".into()),
        ..technology_evidence(TechnologyStatus::StabilityValidated, ValidationLevel::L6Stability)
    };
    assert!(ai.put_validation_evidence(&regression).await.is_err(), "regression refused");

    // Blocked can follow any step and is terminal for the exact context.
    let mut blocked = technology_evidence(TechnologyStatus::Blocked, ValidationLevel::L0Metadata);
    blocked.notes = vec!["security review rejected".into()];
    let cell = ai.put_validation_evidence(&blocked).await.expect("blocked").expect("cell");
    assert_eq!(cell.status, TechnologyStatus::Blocked);
    assert!(!cell.approved_for_auto_selection);
    assert!(!cell.is_auto_selectable());
    assert!(cell.reason.contains("blocked"));
    let after_block = technology_evidence(TechnologyStatus::ApprovedForAutoSelection, ValidationLevel::L6Stability);
    assert!(ai.put_validation_evidence(&after_block).await.is_err(), "nothing follows blocked");

    // A version-level blocker needs no device and creates no matrix cell.
    let mut version_block = technology_evidence(TechnologyStatus::Blocked, ValidationLevel::L0Metadata);
    version_block.build_id = None;
    version_block.device_id = None;
    version_block.driver_version = None;
    version_block.runtime_version = None;
    version_block.model_id = None;
    version_block.quantization = None;
    assert_eq!(ai.put_validation_evidence(&version_block).await.expect("blocked"), None);
}

#[tokio::test]
async fn evidence_is_bound_to_manifest_version_build_device_driver_runtime_model_and_quantization() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    ai.put_technology_manifest(&technology_manifest_fixture()).await.expect("manifest");

    let mut wrong_build = technology_evidence(TechnologyStatus::DeviceValidated, ValidationLevel::L2DeviceSmoke);
    wrong_build.build_id = Some("build-2".into());
    assert!(ai.put_validation_evidence(&wrong_build).await.is_err());
    let mut no_build = technology_evidence(TechnologyStatus::Discovered, ValidationLevel::L0Metadata);
    no_build.build_id = None;
    assert!(ai.put_validation_evidence(&no_build).await.is_err(), "manifest build is required");
    let mut wrong_version = technology_evidence(TechnologyStatus::Discovered, ValidationLevel::L0Metadata);
    wrong_version.technology_version = "9.9.9".into();
    assert!(ai.put_validation_evidence(&wrong_version).await.is_err());
    let mut no_device = technology_evidence(TechnologyStatus::DeviceValidated, ValidationLevel::L2DeviceSmoke);
    no_device.device_id = None;
    assert!(ai.put_validation_evidence(&no_device).await.is_err(), "device status needs a device");

    // Build the chain for device A only.
    for (status, level) in VALIDATION_CHAIN.iter().take(5) {
        ai.put_validation_evidence(&technology_evidence(*status, *level)).await.expect("device A step");
    }
    let matrix = ai.compatibility_matrix("amperite", "0.1.0").await.expect("matrix");
    assert_eq!(matrix.len(), 1);
    assert_eq!(matrix[0].device_id, "gpu:nvidia:uuid-1");
    assert_eq!(matrix[0].build_id.as_deref(), Some("build-1"));
    assert_eq!(matrix[0].driver_version.as_deref(), Some("620.73.04"));
    assert_eq!(matrix[0].runtime_version.as_deref(), Some("13.4"));
    assert_eq!(matrix[0].model_id.as_deref(), Some("qwen/example"));
    assert_eq!(matrix[0].quantization.as_deref(), Some("q4"));

    // Device B does not inherit device A's chain.
    let device_b = ValidationEvidence {
        device_id: Some("gpu:nvidia:uuid-2".into()),
        ..technology_evidence(TechnologyStatus::DeviceValidated, ValidationLevel::L2DeviceSmoke)
    };
    assert!(ai.put_validation_evidence(&device_b).await.is_err());
    // Same device on another driver/runtime is a new context too.
    let other_driver =
        ValidationEvidence { driver_version: Some("999.0".into()), ..technology_evidence(TechnologyStatus::DeviceValidated, ValidationLevel::L2DeviceSmoke) };
    assert!(ai.put_validation_evidence(&other_driver).await.is_err());
    // Another manifest version has its own empty matrix.
    let mut second = technology_manifest_fixture();
    second.descriptor.version = "0.2.0".into();
    second.descriptor.build_id = Some("build-2".into());
    ai.put_technology_manifest(&second).await.expect("second manifest");
    assert!(ai.compatibility_matrix("amperite", "0.2.0").await.expect("matrix").is_empty());
    assert_eq!(ai.compatibility_matrix("amperite", "0.1.0").await.expect("matrix").len(), 1);
    assert_eq!(count(&store, "SELECT count(*) FROM ai.compatibility_matrix").await, 1);
}

#[tokio::test]
async fn registry_hostile_input_is_refused_without_writes() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let mut bad = technology_manifest_fixture();
    bad.descriptor.id = String::new();
    assert!(ai.put_technology_manifest(&bad).await.is_err());
    let mut bad = technology_manifest_fixture();
    bad.descriptor.name = "nul\0name".into();
    assert!(ai.put_technology_manifest(&bad).await.is_err());
    let mut bad = technology_manifest_fixture();
    bad.project_url = "x".repeat(2049);
    assert!(ai.put_technology_manifest(&bad).await.is_err());
    let mut bad = technology_manifest_fixture();
    bad.security_status = SecurityStatus::Blocked;
    assert!(ai.put_technology_manifest(&bad).await.is_err(), "blocked security needs a reason");
    let mut bad = technology_manifest_fixture();
    bad.dependencies = (0..65).map(|i| BuildDependency { name: format!("d{i}"), version: None, license: None, source_url: None }).collect();
    assert!(ai.put_technology_manifest(&bad).await.is_err());
    assert_eq!(count(&store, "SELECT count(*) FROM ai.technology_manifest").await, 0);

    ai.put_technology_manifest(&technology_manifest_fixture()).await.expect("valid manifest");
    let mut bad = technology_evidence(TechnologyStatus::Discovered, ValidationLevel::L0Metadata);
    bad.device_id = Some(String::new());
    assert!(ai.put_validation_evidence(&bad).await.is_err());
    let mut bad = technology_evidence(TechnologyStatus::Discovered, ValidationLevel::L0Metadata);
    bad.notes = vec!["nul\0note".into()];
    assert!(ai.put_validation_evidence(&bad).await.is_err());
    let mut bad = technology_evidence(TechnologyStatus::Discovered, ValidationLevel::L0Metadata);
    bad.verified_at_ms = Some(0);
    assert!(ai.put_validation_evidence(&bad).await.is_err());
    let mut bad = technology_evidence(TechnologyStatus::ApprovedForAutoSelection, ValidationLevel::L5Performance);
    bad.notes = vec!["weak evidence".into()];
    assert!(ai.put_validation_evidence(&bad).await.is_err());
    assert_eq!(count(&store, "SELECT count(*) FROM ai.validation_evidence").await, 0);
    assert_eq!(count(&store, "SELECT count(*) FROM ai.compatibility_matrix").await, 0);
    assert!(ai.compatibility_matrix("", "0.1.0").await.is_err());
    assert!(ai.technology_manifest("", "0.1.0").await.is_err());
}

#[tokio::test]
async fn discovered_runtimes_are_recorded_once_and_never_selectable() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let mut gpu = cfa4_ai_runtime_api::DeviceProfile::empty(
        "gpu:nvidia:0".into(),
        cfa4_ai_runtime_api::DeviceKind::Gpu,
        cfa4_ai_runtime_api::Vendor::Nvidia,
        "RTX".into(),
    );
    gpu.compute.architecture = GpuArchitecture::NvidiaSm { major: 8, minor: 6 };
    gpu.driver_version = Some("580.65".into());
    gpu.runtime_version = Some("13.0".into());
    let devices = [gpu];
    assert_eq!(ai.record_discovered_runtimes(&devices).await.expect("first"), 2, "one manifest and one evidence");
    assert_eq!(ai.record_discovered_runtimes(&devices).await.expect("again"), 0, "a second probe writes nothing");
    let manifest = ai.technology_manifest("cuda-runtime", "13.0").await.expect("get").expect("known");
    assert_eq!(manifest.descriptor.role, cfa4_ai_runtime_api::ComponentRole::Library);
    assert!(ai.technology_manifest("rocm-runtime", "13.0").await.expect("get").is_none(), "no ROCm row on an NVIDIA-only machine");
    let matrix = ai.compatibility_matrix("cuda-runtime", "13.0").await.expect("matrix");
    assert_eq!(matrix.len(), 1);
    assert_eq!(matrix[0].status, TechnologyStatus::Discovered);
    assert!(!matrix[0].is_auto_selectable());
}

fn cache_key_input() -> EngineCacheKeyInput {
    EngineCacheKeyInput {
        model_sha256: "a".repeat(64),
        provider_id: "onnx-migraphx".into(),
        runtime_version: "1.23.0".into(),
        compiler_version: "7.1".into(),
        driver_version: "6.8".into(),
        device_arch: "gfx1100".into(),
        opset: "21".into(),
        input_shapes: vec!["1x3x224x224".into()],
        precision: "fp16".into(),
        profile: "balanced".into(),
        options: std::collections::BTreeMap::from([("level".into(), "3".into()), ("fast".into(), "1".into())]),
    }
}

fn cache_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("cfa4-engine-cache-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn cache_entry(key: &str, path: &std::path::Path, bytes: &[u8]) -> NewEngineCacheEntry {
    let (hash, _) = cfa4_ai_models::sha256_reader(bytes).expect("hash");
    NewEngineCacheEntry {
        key_sha256: key.into(),
        model_id: "m1".into(),
        provider_id: "onnx-migraphx".into(),
        device_arch: "gfx1100".into(),
        runtime_version: "1.23.0".into(),
        compiler_version: "7.1".into(),
        driver_version: "6.8".into(),
        precision: "fp16".into(),
        profile: "balanced".into(),
        artifact_path: path.to_string_lossy().into_owned(),
        artifact_sha256: hash.as_str().into(),
        size_bytes: i64::try_from(bytes.len()).expect("len"),
        compile_ms: 1200,
    }
}

#[test]
fn the_cache_key_covers_every_input_and_ignores_the_option_order() {
    let base = cache_key_input();
    let key = base.key();
    assert_eq!(key.len(), 64);
    let mut reordered = base.clone();
    reordered.options = std::collections::BTreeMap::from([("fast".into(), "1".into()), ("level".into(), "3".into())]);
    assert_eq!(reordered.key(), key, "option order is not part of the key");
    let changes: [fn(&mut EngineCacheKeyInput); 9] = [
        |i| i.model_sha256 = "b".repeat(64),
        |i| i.provider_id = "onnx-tensorrt".into(),
        |i| i.runtime_version = "1.24.0".into(),
        |i| i.compiler_version = "7.2".into(),
        |i| i.driver_version = "6.9".into(),
        |i| i.device_arch = "gfx1030".into(),
        |i| i.precision = "fp32".into(),
        |i| i.input_shapes = vec!["1x3x256x256".into()],
        |i| {
            i.options.insert("level".into(), "2".into());
        },
    ];
    for change in changes {
        let mut other = base.clone();
        change(&mut other);
        assert_ne!(other.key(), key);
    }
    let mut slid = base.clone();
    slid.profile = "balance".into();
    slid.precision = "fp16d".into();
    let mut plain = base.clone();
    plain.profile = "dbalance".into();
    plain.precision = "fp16".into();
    assert_ne!(slid.key(), plain.key(), "a value cannot slide into its neighbour");
}

#[test]
fn a_damaged_foreign_or_linked_cache_file_is_never_loaded() {
    let root = cache_dir("verify");
    let key = cache_key_input().key();
    let dir = prepare_engine_cache_dir(&root, "amd", &key).expect("dir");
    let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&dir).expect("meta").permissions());
    assert_eq!(mode & 0o777, 0o700);
    assert!(prepare_engine_cache_dir(&root, "../x", &key).is_err());
    assert!(prepare_engine_cache_dir(&root, "amd", "nothex").is_err());
    let file = dir.join("model.engine");
    std::fs::write(&file, b"compiled").expect("write");
    let entry = |path: &std::path::Path, bytes: &[u8]| {
        let new = cache_entry(&key, path, bytes);
        EngineCacheEntry {
            key_sha256: new.key_sha256,
            model_id: new.model_id,
            provider_id: new.provider_id,
            device_arch: new.device_arch,
            runtime_version: new.runtime_version,
            compiler_version: new.compiler_version,
            driver_version: new.driver_version,
            precision: new.precision,
            profile: new.profile,
            artifact_path: new.artifact_path,
            artifact_sha256: new.artifact_sha256,
            size_bytes: new.size_bytes,
            compile_ms: new.compile_ms,
            created_ms: 0,
            last_used_ms: 0,
            state: "ready".into(),
        }
    };
    assert_eq!(verify_engine_artifact(&root, &entry(&file, b"compiled")), Ok(()));
    std::fs::write(&file, b"tampered").expect("damage");
    assert!(verify_engine_artifact(&root, &entry(&file, b"compiled")).is_err(), "another content with the same size");
    std::fs::write(&file, b"short").expect("damage");
    assert!(verify_engine_artifact(&root, &entry(&file, b"compiled")).is_err(), "another size");
    std::fs::remove_file(&file).expect("remove");
    assert!(verify_engine_artifact(&root, &entry(&file, b"compiled")).is_err(), "missing file");
    let outside = cache_dir("outside");
    let foreign = outside.join("foreign.engine");
    std::fs::write(&foreign, b"compiled").expect("write");
    assert!(verify_engine_artifact(&root, &entry(&foreign, b"compiled")).is_err(), "a file outside the cache root");
    std::os::unix::fs::symlink(&foreign, &file).expect("link");
    assert!(verify_engine_artifact(&root, &entry(&file, b"compiled")).is_err(), "a link into the cache");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
}

#[tokio::test]
async fn the_engine_cache_keeps_one_ready_entry_per_key_and_evicts_the_oldest_first() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let root = cache_dir("rows");
    let key_a = "a".repeat(64);
    let key_b = "b".repeat(64);
    let key_c = "c".repeat(64);
    let path = root.join("x.engine");
    assert!(ai.use_engine_cache(&key_a).await.expect("miss").is_none());
    let first = ai.put_engine_cache(&cache_entry(&key_a, &path, b"one")).await.expect("put");
    assert_eq!((first.state.as_str(), first.size_bytes), ("ready", 3));
    // a concurrent second compile of the same key loses: the first row stays as it is
    let mut second = cache_entry(&key_a, &path, b"other-bytes");
    second.compile_ms = 9;
    let kept = ai.put_engine_cache(&second).await.expect("second put");
    assert_eq!((kept.artifact_sha256.as_str(), kept.compile_ms), (first.artifact_sha256.as_str(), 1200));
    ai.put_engine_cache(&cache_entry(&key_b, &path, b"twotwo")).await.expect("b");
    ai.put_engine_cache(&cache_entry(&key_c, &path, b"333")).await.expect("c");
    assert_eq!(ai.engine_cache_total_bytes().await.expect("total"), 12);
    assert!(ai.put_engine_cache(&cache_entry("short", &path, b"x")).await.is_err());
    // the use of `a` makes `b` the oldest
    ai.use_engine_cache(&key_a).await.expect("use").expect("ready");
    let removed = ai.evict_engine_cache(9).await.expect("evict");
    assert_eq!(removed.iter().map(|e| e.key_sha256.as_str()).collect::<Vec<_>>(), [key_b.as_str()]);
    assert_eq!(ai.engine_cache_total_bytes().await.expect("total"), 6);
    assert!(ai.evict_engine_cache(DEFAULT_ENGINE_CACHE_LIMIT_BYTES).await.expect("nothing to do").is_empty());
    // an invalid entry is never used again, leaves first, and its key can be compiled again
    assert!(ai.invalidate_engine_cache(&key_a).await.expect("invalidate"));
    assert!(ai.use_engine_cache(&key_a).await.expect("use").is_none());
    let removed = ai.evict_engine_cache(DEFAULT_ENGINE_CACHE_LIMIT_BYTES).await.expect("evict invalid");
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].key_sha256, key_a);
    ai.put_engine_cache(&cache_entry(&key_a, &path, b"again")).await.expect("recompile");
    assert!(ai.invalidate_engine_cache(&key_c).await.expect("invalidate"));
    let replaced = ai.put_engine_cache(&cache_entry(&key_c, &path, b"new-c")).await.expect("replace invalid");
    assert_eq!((replaced.state.as_str(), replaced.size_bytes), ("ready", 5));
    assert!(ai.delete_engine_cache(&key_c).await.expect("delete"));
    assert!(!ai.delete_engine_cache(&key_c).await.expect("again"));
    assert_eq!(ai.engine_cache_entries().await.expect("list").len(), 1);
    // two compiles of one new key finishing together leave one row, and both callers see the same winner
    let key_d = "d".repeat(64);
    let (entry_left, entry_right) = (cache_entry(&key_d, &path, b"left"), cache_entry(&key_d, &path, b"right"));
    let (left, right) = tokio::join!(ai.put_engine_cache(&entry_left), ai.put_engine_cache(&entry_right));
    let (left, right) = (left.expect("left"), right.expect("right"));
    assert_eq!(left.artifact_sha256, right.artifact_sha256);
    assert_eq!(ai.engine_cache_entries().await.expect("list").len(), 2);
    let _ = std::fs::remove_dir_all(&root);
}

fn context(task: &str) -> crate::DecisionContext {
    crate::DecisionContext {
        model_hash: None,
        agent_id: "agent-1".into(),
        task_id: task.into(),
        run_id: None,
        step_id: None,
        policy_version: "policy/1".into(),
        confidence: crate::Confidence::Low,
        snapshot: std::collections::BTreeMap::from([("gpu:uuid:a4000.free_vram".into(), "8589934592".into())]),
    }
}

#[tokio::test]
async fn a_decision_is_linked_to_its_outcome_and_review_and_nothing_is_rewritten() {
    use crate::{DecisionOutcome, DecisionState, OutcomeStatus, Reviewer};
    use cfa4_ai_runtime_api::{ExecutionReport, Fallback};

    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let plan = execution_plan(1, "plan");

    // G-AC-2: without the context nothing is recorded
    let mut bare = context("t-1");
    bare.agent_id = String::new();
    assert!(ai.record_decision(&plan, decision("d-1", "plan-1", 1, "why"), &bare).await.is_err());
    assert!(ai.record_decision(&plan, decision("d-1", "other", 1, "why"), &context("t-1")).await.is_err());
    let record = ai.record_decision(&plan, decision("d-1", "plan-1", 1, "why"), &context("t-1")).await.expect("record");
    for key in ["agent_id", "task_id", "policy_version", "confidence", "snapshot.gpu:uuid:a4000.free_vram"] {
        assert!(record.inputs.contains_key(key), "{key}");
    }
    assert_eq!(ai.decision_state("d-1").await.expect("state"), Some(DecisionState::Preliminary));
    assert_eq!(ai.decision_state("nope").await.expect("state"), None);
    assert!(ai.review_decision("d-1", false, Reviewer::Human, "istvan", "no result yet").await.is_err());

    // G-AC-4: a failure and a fallback are written down
    let mut report = ExecutionReport::new("amperite", "model-1");
    report.error_code = Some("OUT_OF_MEMORY".into());
    report.fallback = Some(Fallback { from: "cuda".into(), to: "cpu".into(), reason: "no VRAM".into() });
    let failed = DecisionOutcome::from_report("d-1", 1, &report);
    assert_eq!((failed.status, failed.peak_vram_bytes), (OutcomeStatus::Failed, None));
    assert!(ai.put_decision_outcome(&failed).await.expect("outcome"));
    assert!(!ai.put_decision_outcome(&failed).await.expect("again"));
    assert!(ai.put_decision_outcome(&DecisionOutcome::new("d-1", 1, OutcomeStatus::Succeeded)).await.is_err());
    assert!(ai.put_decision_outcome(&DecisionOutcome::new("d-1", 2, OutcomeStatus::Failed)).await.is_err(), "no failure class");
    assert!(ai.put_decision_outcome(&DecisionOutcome::new("unknown", 1, OutcomeStatus::Succeeded)).await.is_err());
    // G-AC-6: a nonsense measurement is refused
    let mut huge = DecisionOutcome::new("d-1", 2, OutcomeStatus::Succeeded);
    huge.peak_vram_bytes = Some(u64::MAX);
    assert!(ai.put_decision_outcome(&huge).await.is_err());

    assert!(ai.review_decision("d-1", true, Reviewer::Check, "output-check", "looks fine").await.is_err(), "it failed");
    huge.peak_vram_bytes = Some(1 << 30);
    assert!(ai.put_decision_outcome(&huge).await.expect("second attempt"));
    assert_eq!(ai.decision_outcomes("d-1").await.expect("outcomes"), vec![failed, huge]);
    assert_eq!(ai.decision_state("d-1").await.expect("state"), Some(DecisionState::Closed));
    ai.review_decision("d-1", true, Reviewer::Check, "output-check", "verified").await.expect("validate");
    assert_eq!(ai.decision_state("d-1").await.expect("state"), Some(DecisionState::Validated));
    ai.review_decision("d-1", false, Reviewer::Human, "istvan", "wrong output").await.expect("reject");
    assert_eq!(ai.decision_state("d-1").await.expect("state"), Some(DecisionState::Rejected));

    // G-AC-5: the database refuses to change or remove a row
    let client = cfa4_store::ext::client(&store).await.expect("client");
    for sql in [
        "UPDATE ai.decision_outcome SET status = status",
        "DELETE FROM ai.decision_outcome",
        "UPDATE ai.decision_review SET reason = reason",
        "DELETE FROM ai.decision_review",
    ] {
        assert!(client.batch_execute(sql).await.is_err(), "{sql}");
    }
}

#[tokio::test]
async fn a_lost_report_is_reconciled_from_the_task_once() {
    use crate::{DecisionState, OutcomeStatus};

    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let plan = execution_plan(1, "plan");
    ai.record_decision(&plan, decision("old", "plan-1", 1, "first try"), &context("t-9")).await.expect("old");
    ai.record_decision(&plan, decision("new", "plan-1", 2, "second try"), &context("t-9")).await.expect("new");
    let client = cfa4_store::ext::client(&store).await.expect("client");
    client
        .batch_execute("INSERT INTO tasks.task (id, state, class_rank, priority, submitted_at, version, doc) VALUES ('t-9', 'queued', 0, 0, now(), 0, '{}')")
        .await
        .expect("task");
    assert_eq!(ai.reconcile_decision_outcomes().await.expect("nothing ended"), 0);
    client.batch_execute("UPDATE tasks.task SET state = 'running' WHERE id = 't-9'").await.expect("running");
    assert_eq!(ai.decision_state("new").await.expect("state"), Some(DecisionState::Final));
    client.batch_execute("UPDATE tasks.task SET state = 'failed' WHERE id = 't-9'").await.expect("failed");
    assert_eq!(ai.reconcile_decision_outcomes().await.expect("reconcile"), 1);
    assert_eq!(ai.reconcile_decision_outcomes().await.expect("again"), 0);
    let outcomes = ai.decision_outcomes("new").await.expect("outcomes");
    assert_eq!((outcomes[0].status, outcomes[0].failure_class.as_deref()), (OutcomeStatus::Failed, Some("UNREPORTED")));
    assert!(ai.decision_outcomes("old").await.expect("outcomes").is_empty(), "the abandoned plan was never run");

    // an AI job has no `tasks.task` row: its own phase is what ended
    ai.record_decision(&plan, decision("job", "plan-1", 3, "onnx job"), &context("t-10")).await.expect("job decision");
    client
        .batch_execute(
            "INSERT INTO ai.job (id, task_id, capability, implementation, route_decision, phase) \
             VALUES ('00000000-0000-7000-8000-000000000010', 't-10', 'onnx.inference', 'relu', '{}', 'running')",
        )
        .await
        .expect("job");
    assert_eq!(ai.reconcile_decision_outcomes().await.expect("still running"), 0);
    client.batch_execute("UPDATE ai.job SET phase = 'cancelled' WHERE task_id = 't-10'").await.expect("cancelled");
    assert_eq!(ai.reconcile_decision_outcomes().await.expect("reconcile the job"), 1);
    assert_eq!(ai.decision_outcomes("job").await.expect("outcomes")[0].status, OutcomeStatus::Cancelled);
}

#[tokio::test]
async fn a_package_keeps_identical_files_in_two_folders_and_its_lineage() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let in_folder =
        |name: &str| Artifact { role: Some("config".into()), shard_no: None, inspection: Some(serde_json::json!({"schema": 1})), ..artifact(SHA_A, name) };
    let package = model(90, "test/sharded", vec![in_folder("a/config.json"), in_folder("b/config.json")]);
    ai.put_model(&package).await.expect("two identical files");
    let read = ai.model_by_key("test/sharded").await.expect("read").expect("there");
    assert_eq!(read.model.artifacts, package.artifacts);

    for bad in [
        vec![in_folder("a/config.json"), in_folder("a/config.json")],
        vec![in_folder("../config.json")],
        vec![Artifact { role: Some("code".into()), ..in_folder("x.json") }],
        vec![Artifact { shard_no: Some(-1), ..in_folder("x.json") }],
        vec![Artifact { inspection: Some(serde_json::json!("x".repeat(70_000))), ..in_folder("x.json") }],
    ] {
        assert!(ai.put_model(&model(91, "test/bad", bad)).await.is_err());
    }

    let from = Lineage {
        parent_key: "test/base".into(),
        parent_package: Some(SHA_A.into()),
        relation: "adapter_of".into(),
        tool: "peft".into(),
        tool_version: "1".into(),
        params: serde_json::json!({"r": 8}),
    };
    assert!(ai.add_lineage("test/sharded", &from).await.expect("kept"));
    assert!(ai.add_lineage("test/sharded", &from).await.expect("once"));
    assert!(!ai.add_lineage("test/unknown", &from).await.expect("unknown model"));
    assert!(ai.add_lineage("test/sharded", &Lineage { relation: "copied".into(), ..from.clone() }).await.is_err());
    // the parent was never stored: the row names it all the same
    assert_eq!(ai.lineage("test/sharded").await.expect("read"), vec![from.clone()]);
    assert!(ai.adapters_of("test/parent-of-none").await.expect("none").is_empty());
    let adapter = Lineage { relation: "adapter_of".into(), ..from };
    assert!(ai.add_lineage("test/sharded", &adapter).await.expect("kept"));
    assert_eq!(ai.adapters_of(&adapter.parent_key).await.expect("read"), ["test/sharded"]);

    // v15 (G2) and v14 (LU-1) roll back cleanly; v13 (ST-3) cannot: the old key cannot hold two files with one hash.
    assert_eq!(store.rollback("ai").await.expect("SZ4c down"), Some(19));
    assert_eq!(store.rollback("ai").await.expect("AGUI-F3 down"), Some(18));
    assert_eq!(store.rollback("ai").await.expect("MR-26 down"), Some(17));
    assert_eq!(store.rollback("ai").await.expect("F6 down"), Some(16));
    assert_eq!(store.rollback("ai").await.expect("G2 down"), Some(15));
    assert_eq!(store.rollback("ai").await.expect("LU-1 down"), Some(14));
    let err = store.rollback("ai").await;
    assert!(err.is_err(), "the old key cannot hold two files with one hash");
    // the code reads the LU-1 columns: bring v14 and v15 back before reading
    assert_eq!(
        store.migrate().await.expect("up again"),
        vec![("ai".to_owned(), 14), ("ai".to_owned(), 15), ("ai".to_owned(), 16), ("ai".to_owned(), 17), ("ai".to_owned(), 18), ("ai".to_owned(), 19)]
    );
    assert_eq!(ai.model_by_key("test/sharded").await.expect("read").expect("there").model.artifacts.len(), 2);
}

fn gesture(actor: cfa4_workforce::ActorKind) -> cfa4_workforce::HumanDecision {
    cfa4_workforce::HumanDecision {
        actor,
        decision: cfa4_workforce::HumanDecisionKind::Approved,
        decided_by: "istvan".into(),
        reason: "seen in two runs".into(),
        decided_at: "2026-12-30T12:00:00Z".into(),
        policy_version: "policy/1".into(),
    }
}

#[tokio::test]
async fn experience_warns_and_a_rule_lives_only_after_a_person_approved_it() {
    use crate::{DecisionOutcome, OutcomeStatus, PolicyAction, PolicyState};
    use cfa4_ai_runtime_api::GpuRuleContent;
    use cfa4_workforce::ActorKind;

    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let plan = execution_plan(1, "plan");
    let chosen = |id: &str| {
        let mut record = decision(id, "plan-1", 1, "see /home/someone/secret.bin token=abc");
        for (key, value) in [("device_fingerprint", "nvidia:a4000"), ("driver_version", "1"), ("technology", "amperite@0.1"), ("precision", "fp16")] {
            record.inputs.insert(key.into(), value.into());
        }
        record.inputs.insert("private_note".into(), "do not export".into());
        record
    };
    for (id, peak) in [("d-1", 3_u64), ("d-2", 5)] {
        ai.record_decision(&plan, chosen(id), &context("t-1")).await.expect("record");
        let mut outcome = DecisionOutcome::new(id, 1, OutcomeStatus::Failed);
        outcome.failure_class = Some("OUT_OF_MEMORY".into());
        outcome.peak_vram_bytes = Some(peak);
        outcome.estimated_vram_bytes = Some(2);
        ai.put_decision_outcome(&outcome).await.expect("outcome");
    }

    // G-AC-7: every row names its decisions
    let rows = ai.experience().await.expect("experience");
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].runs, rows[0].failed, rows[0].max_peak_vram_bytes, rows[0].mean_vram_estimate_gap_bytes), (2, 2, Some(5), Some(2)));
    let mut ids = rows[0].decision_ids.clone();
    ids.sort();
    assert_eq!(ids, ["d-1", "d-2"]);
    let third = ai.record_decision(&plan, chosen("d-3"), &context("t-1")).await.expect("third");
    assert_eq!(ai.experience_warnings(&third).await.expect("warnings"), ["this combination failed in 2 of 2 earlier runs: OUT_OF_MEMORY"]);

    // G-AC-8 and G-AC-9: experience and a proposal change nothing
    let content = GpuRuleContent::VramMargin { device_fingerprint: "nvidia:a4000".into(), margin_bytes: 1 << 30 };
    assert!(ai.propose_policy("p-1", &content, &["nope".into()], "agent").await.is_err());
    assert!(ai.propose_policy("p-1", &content, &[], "agent").await.is_err());
    ai.propose_policy("p-1", &content, &["d-1".into(), "d-2".into()], "agent").await.expect("propose");
    assert_eq!(ai.approved_gpu_rules().await.expect("rules"), cfa4_ai_runtime_api::GpuRuleSet::default());
    for actor in [ActorKind::Agent, ActorKind::Mcp, ActorKind::Cli, ActorKind::Automation, ActorKind::Model, ActorKind::Provider] {
        assert!(ai.decide_policy("p-1", PolicyAction::Approve, &gesture(actor)).await.is_err(), "{actor:?}");
    }
    let human = gesture(ActorKind::Human);
    assert!(ai.decide_policy("p-1", PolicyAction::Revoke, &human).await.is_err(), "not approved yet");
    let approved = ai.decide_policy("p-1", PolicyAction::Approve, &human).await.expect("approve");
    assert!(ai.decide_policy("p-1", PolicyAction::Reject, &human).await.is_err());
    let rules = ai.approved_gpu_rules().await.expect("rules");
    assert_eq!((rules.version, rules.rules.len()), (approved, 1));

    ai.propose_policy("p-2", &content, &["d-1".into()], "agent").await.expect("second");
    let folder = std::env::temp_dir().join(format!("cfa4-gpu-export-{}-{approved}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("folder");
    // G-AC-11
    let summary = ai.export_gpu_decisions(&folder, &[]).await.expect("export");
    assert_eq!((summary.decisions, summary.outcomes, summary.experiences, summary.rules), (3, 2, 1, 2));
    assert!(ai.export_gpu_decisions(&folder, &[]).await.is_err(), "an export never overwrites");
    let root = folder.join("GPU-AGENT-DECISIONS");
    let read = |file: &str| std::fs::read_to_string(root.join(file)).expect("file");
    let decisions = read("decisions/pending/decisions.jsonl");
    for private in ["/home/", "token=abc", "private_note", "do not export"] {
        assert!(!decisions.contains(private), "{private}");
    }
    let schema: serde_json::Value = serde_json::from_str(&read("registry/decision-schema.json")).expect("schema");
    for line in decisions.lines() {
        let value: serde_json::Value = serde_json::from_str(line).expect("json");
        let object = value.as_object().expect("object");
        for key in schema["required"].as_array().expect("required") {
            assert!(object.contains_key(key.as_str().expect("name")), "{key}");
        }
        assert!(object.keys().all(|key| schema["properties"].get(key).is_some()));
    }
    serde_json::from_str::<serde_json::Value>(&read("registry/gpu-capability-schema.json")).expect("schema");
    assert!(read("policies/gpu-allocation/rules.jsonl").contains("p-1"));
    assert!(read("learning/candidate-rules/candidates.jsonl").contains("p-2"));
    let _ = std::fs::remove_dir_all(&folder);

    let revoked = ai.decide_policy("p-1", PolicyAction::Revoke, &human).await.expect("revoke");
    let rules = ai.approved_gpu_rules().await.expect("rules");
    assert_eq!((rules.version, rules.rules.len()), (revoked, 0));
    assert_eq!(ai.policy_candidate("p-1").await.expect("read").map(|p| p.state), Some(PolicyState::Revoked));

    let client = cfa4_store::ext::client(&store).await.expect("client");
    for sql in ["UPDATE ai.policy_event SET state = state", "DELETE FROM ai.policy_candidate"] {
        assert!(client.batch_execute(sql).await.is_err(), "{sql}");
    }
}

#[tokio::test]
async fn a_consent_is_revoked_not_deleted_and_usage_is_summed_with_unknowns_left_out() {
    use cfa4_provider::{Consent, DataClass, ProjectId};
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store.clone());
    let project = ProjectId::parse(&uuid(7)).expect("id");
    let consent = Consent { project: project.clone(), endpoint: "cloud".into(), destination: "https://api.example:443/v1".into(), data: DataClass::UserText };
    assert!(ai.grant_consent(&consent, "user").await.expect("grant"));
    assert!(!ai.grant_consent(&consent, "user").await.expect("already in force"));
    assert!(ai.grant_consent(&Consent { data: DataClass::Private, ..consent.clone() }, "user").await.is_err());
    assert_eq!(ai.consents().await.expect("read"), vec![consent.clone()]);
    assert!(ai.revoke_consent(&consent).await.expect("revoke"));
    assert!(!ai.revoke_consent(&consent).await.expect("gone"));
    assert!(ai.consents().await.expect("read").is_empty());
    assert!(ai.grant_consent(&consent, "user").await.expect("again"));
    assert_eq!(count(&store, "SELECT count(*) FROM ai.provider_consent").await, 2);

    let used = NewUsage {
        project: Some(project.clone()),
        endpoint: "cloud".into(),
        model: "m".into(),
        outcome: UsageOutcome::Done,
        input_tokens: Some(10),
        output_tokens: Some(5),
        estimated_cost_micros: Some(3),
    };
    ai.record_usage(&used).await.expect("kept");
    ai.record_usage(&NewUsage { outcome: UsageOutcome::Cancelled, input_tokens: None, output_tokens: None, estimated_cost_micros: None, ..used.clone() })
        .await
        .expect("kept");
    assert!(ai.record_usage(&NewUsage { input_tokens: Some(u64::MAX), ..used }).await.is_err());
    let totals = ai.usage_totals(Some(&project)).await.expect("totals");
    assert_eq!(
        totals,
        vec![UsageTotal {
            endpoint: "cloud".into(),
            model: "m".into(),
            requests: 2,
            unpriced: 1,
            input_tokens: 10,
            output_tokens: 5,
            estimated_cost_micros: 3
        }]
    );
}

#[tokio::test]
async fn a_surface_is_kept_at_its_newest_version_per_project() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let (mine, theirs) = (uuid(1), uuid(2));
    let key = SurfaceKey { project_uuid: &mine, job_id: "t-1", surface_id: "s" };
    assert!(ai.put_surface(key, "agent", 2, &json!({"v": 2})).await.expect("put"));
    assert!(!ai.put_surface(key, "agent", 1, &json!({"v": 1})).await.expect("stale"));
    assert!(!ai.put_surface(key, "agent", 2, &json!({"v": "again"})).await.expect("same version"));
    assert!(ai.put_surface(key, "agent", 3, &json!({"v": 3})).await.expect("newer"));
    let rows = ai.surfaces(&mine, "t-1").await.expect("read");
    assert_eq!(rows, vec![SurfaceRow { surface_id: "s".into(), agent: "agent".into(), version: 3, snapshot: json!({"v": 3}) }]);
    assert!(ai.surfaces(&theirs, "t-1").await.expect("other project").is_empty());
    assert!(!ai.delete_surface(SurfaceKey { project_uuid: &theirs, ..key }).await.expect("not theirs"));
    assert!(ai.delete_surface(key).await.expect("delete"));
    assert!(ai.surfaces(&mine, "t-1").await.expect("gone").is_empty());
    assert!(ai.put_surface(key, "agent", 0, &json!({})).await.is_err());
    assert!(ai.put_surface(key, "agent", 4, &json!({"big": "x".repeat(MAX_SURFACE_BYTES)})).await.is_err());
}

/// R8.5 of CFA4-DONOR-UPSTASH-WORKFLOW-001: what recording a decision costs the caller.
#[tokio::test]
#[ignore = "R8.5 measurement, run with CFA4_PG_DURABLE=1"]
async fn measure_the_time_to_record_a_decision() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let plan = execution_plan(1, "plan");
    let mut times = Vec::new();
    for i in 0..200_u64 {
        let started = std::time::Instant::now();
        ai.record_decision(&plan, decision(&format!("m-{i}"), "plan-1", i, "why"), &context("t-1")).await.expect("record");
        times.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    println!("MEASURE decisions={} record_decision_p50_ms={:.3} p95_ms={:.3}", times.len(), times[times.len() / 2], times[times.len() * 95 / 100]);
}
