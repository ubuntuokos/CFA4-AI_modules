use cfa4_ai_train::Checkpoint;
use cfa4_store::testdb::{count, setup};
use serde_json::json;

use super::*;

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn uuid(n: u32) -> String {
    format!("0190b000-0000-7000-8000-{n:012x}")
}

fn job(n: u32, task: &str) -> NewJob {
    NewJob { id: uuid(n), task_id: task.into(), kind: "lora".into(), title: "Hungarian subtitles".into(), base_model_sha256: Some(SHA_A.into()) }
}

fn ckpt(step: u64) -> Checkpoint {
    Checkpoint {
        step,
        weights_path: format!("/data/run/ckpt-{step:08}.safetensors").into(),
        weights_sha256: SHA_A.into(),
        size_bytes: 1024,
        optimizer_path: Some(format!("/data/run/ckpt-{step:08}.optimizer.json").into()),
        optimizer_sha256: Some(SHA_B.into()),
    }
}

#[tokio::test]
async fn a_job_is_kept_per_task_and_hostile_values_are_refused() {
    let Some((_db, store)) = setup().await else { return };
    let t = TrainStore::new(store.clone());
    let first = t.put_job(&job(1, "task-1")).await.expect("put");
    let again = t.put_job(&NewJob { title: "renamed".into(), ..job(2, "task-1") }).await.expect("same task");
    assert_eq!((again.id.as_str(), again.title.as_str()), (first.id.as_str(), "renamed"), "one job per task");
    assert_eq!(t.job_for_task("task-1").await.expect("get"), Some(again));
    assert_eq!(t.job_for_task("nope").await.expect("get"), None);
    assert!(t.put_job(&NewJob { kind: "free-for-all".into(), ..job(3, "t3") }).await.is_err());
    assert!(t.put_job(&NewJob { base_model_sha256: Some("xyz".into()), ..job(3, "t3") }).await.is_err());
    assert!(t.put_job(&NewJob { id: "not-a-uuid".into(), ..job(3, "t3") }).await.is_err());
    assert_eq!(count(&store, "SELECT count(*) FROM train.job").await, 1);
}

#[tokio::test]
async fn configuration_changes_are_logged_with_a_reason() {
    let Some((_db, store)) = setup().await else { return };
    let t = TrainStore::new(store.clone());
    let j = t.put_job(&job(1, "task-1")).await.expect("job");
    assert_eq!(t.add_config(&uuid(10), &j.id, &json!({"lr": 0.1, "batch": 8}), "").await.expect("original"), 0);
    assert!(t.add_config(&uuid(11), &j.id, &json!({"lr": 0.05, "batch": 4}), "").await.is_err(), "no silent change");
    assert_eq!(t.add_config(&uuid(11), &j.id, &json!({"lr": 0.05, "batch": 4}), "VRAM 11.2 GB free, batch halved").await.expect("adjusted"), 1);
    assert_eq!(count(&store, "SELECT count(*) FROM train.config").await, 2);
}

#[tokio::test]
async fn a_checkpoint_is_valid_only_after_it_is_marked_and_resume_picks_the_newest_valid_one() {
    let Some((_db, store)) = setup().await else { return };
    let t = TrainStore::new(store.clone());
    let j = t.put_job(&job(1, "task-1")).await.expect("job");
    let r1 = t.start_run(&uuid(20), &j.id, 42, None).await.expect("run");
    assert_eq!((r1.seq, r1.state.as_str()), (0, "running"));
    t.record_checkpoint(&uuid(30), &r1.id, &ckpt(20)).await.expect("record");
    assert_eq!(t.latest_valid_checkpoint(&j.id).await.expect("latest"), None, "recorded is not valid yet");
    assert!(t.mark_checkpoint_valid(&uuid(30)).await.expect("mark"));
    t.record_checkpoint(&uuid(31), &r1.id, &ckpt(40)).await.expect("record 40");
    let newest = t.latest_valid_checkpoint(&j.id).await.expect("latest").expect("one");
    assert_eq!(newest.step, 20, "step 40 was never marked valid");
    assert_eq!(newest.to_checkpoint().expect("core view"), ckpt(20));
    assert!(t.record_checkpoint(&uuid(32), &r1.id, &ckpt(20)).await.is_err(), "one checkpoint per run and step");
    assert!(t.set_run_state(&r1.id, "stopped", 25, "killed").await.expect("end"));
    let r2 = t.start_run(&uuid(21), &j.id, 42, Some(&r1.id)).await.expect("resumed run");
    assert_eq!((r2.seq, r2.resumed_from.as_deref()), (1, Some(r1.id.as_str())));
    t.record_checkpoint(&uuid(33), &r2.id, &ckpt(60)).await.expect("record 60");
    t.mark_checkpoint_valid(&uuid(33)).await.expect("mark");
    assert_eq!(t.latest_valid_checkpoint(&j.id).await.expect("latest").map(|c| c.step), Some(60), "across runs");
    let ended = t.run(&r1.id).await.expect("run").expect("row");
    assert_eq!((ended.state.as_str(), ended.last_step), ("stopped", 25));
    assert!(ended.ended_at.is_some());
    assert!(t.set_run_state(&r1.id, "exploded", 1, "").await.is_err());
}

#[tokio::test]
async fn adapters_and_provenance_are_recorded_and_the_schema_rolls_back() {
    let Some((_db, store)) = setup().await else { return };
    let t = TrainStore::new(store.clone());
    let j = t.put_job(&job(1, "task-1")).await.expect("job");
    let adapter = NewAdapter {
        id: uuid(40),
        job_id: j.id.clone(),
        base_model_sha256: SHA_A.into(),
        version: 1,
        path: "/data/a.safetensors".into(),
        sha256: SHA_B.into(),
        config: json!({"r": 8}),
    };
    t.put_adapter(&adapter).await.expect("adapter");
    assert!(t.put_adapter(&NewAdapter { id: uuid(41), ..adapter.clone() }).await.is_err(), "one row per job and version");
    assert!(t.put_adapter(&NewAdapter { id: uuid(42), version: 0, ..adapter }).await.is_err());
    let prov = NewProvenance {
        id: uuid(50),
        job_id: j.id.clone(),
        subject: "dataset".into(),
        name: "my subtitles".into(),
        source: "local".into(),
        license: "unknown".into(),
        sha256: None,
    };
    t.add_provenance(&prov).await.expect("provenance: an unknown licence is recorded, not refused");
    assert!(t.add_provenance(&NewProvenance { id: uuid(51), subject: "weights".into(), ..prov }).await.is_err());
    assert_eq!((count(&store, "SELECT count(*) FROM train.adapter").await, count(&store, "SELECT count(*) FROM train.provenance").await), (1, 1));
    assert_eq!(store.rollback("train").await.expect("down"), Some(1));
    assert_eq!(store.rollback("train").await.expect("nothing left"), None);
    assert_eq!(store.migrate().await.expect("up"), vec![("train".to_owned(), 1)]);
}
