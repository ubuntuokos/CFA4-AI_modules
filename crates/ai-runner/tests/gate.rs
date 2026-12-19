//! The AI-F2 exit gate on a real PostgreSQL: every state change in the database, a worker crash,
//! cancel, out-of-memory, a restart of CFA4 and a database outage, and a kill at every point of
//! the start: the worker runs at most once per attempt. Scripted `/bin/sh` workers speak the
//! protocol; the ONNX worker has its own tests.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cfa4_ai_jobs::{FailureKind, JobClass, JobProfile};
use cfa4_ai_runner::{ALL_PHASES, Finished, JobRun, Runner, RunnerError, Step, phase_name};
use cfa4_ai_store::{AiStore, NewAiJob, phase_follows};
use cfa4_ai_workers::{Timeouts, WorkerCommand};
use cfa4_store::testdb::setup;
use serde_json::json;

const MODEL: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const INPUT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const IMPL: &str = "test-model";
const PROJECT: &str = "project-1";

fn uuid(n: u32) -> String {
    format!("0190a000-0000-7000-8000-{n:012x}")
}

fn profile() -> JobProfile {
    JobProfile {
        capability: "test.cap".into(),
        implementation: IMPL.into(),
        class: JobClass::Background,
        seed: 7,
        params: json!({}),
        model_sha256: MODEL.into(),
        input_sha256: INPUT.into(),
        ram_bytes: 1 << 20,
        cpu_milli: 1000,
        vram_bytes: None,
        vendor: None,
    }
}

/// A worker script. Every start appends a line to `starts`, every run to `runs`.
fn script(dir: &Path, name: &str, body: &str, starts: &Path, runs: &Path) -> WorkerCommand {
    let path: PathBuf = dir.join(format!("{name}.sh"));
    let text = format!(
        "echo s >> '{}'\nprintf '%s\\n' '{{\"type\":\"ready\",\"protocol\":1}}'\nread line\necho r >> '{}'\n{body}\n",
        starts.display(),
        runs.display()
    );
    std::fs::write(&path, text).unwrap();
    WorkerCommand { program: "/bin/sh".into(), args: vec![path.display().to_string()], env: vec![] }
}

const DONE: &str = "printf '%s\\n' '{\"type\":\"result\",\"output\":{\"ok\":true}}'";

fn lines(p: &Path) -> usize {
    std::fs::read_to_string(p).map(|s| s.lines().count()).unwrap_or(0)
}

fn job(task: &str, worker: WorkerCommand) -> JobRun {
    JobRun {
        task_id: task.into(),
        profile: profile(),
        project_ref: PROJECT.into(),
        worker,
        timeouts: Timeouts { ready: Duration::from_secs(5), grace: Duration::from_millis(300) },
        deadline: Duration::from_secs(10),
        input: json!({"x": 1}),
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

async fn put(ai: &AiStore, n: u32, task: &str, accept: bool) {
    ai.put_job(&NewAiJob { id: uuid(n), task_id: task.into(), capability: "test.cap".into(), implementation: IMPL.into(), route_decision: json!({}) })
        .await
        .unwrap();
    if accept {
        accept_licence(ai).await;
    }
}

async fn accept_licence(ai: &AiStore) {
    ai.accept_license(&uuid(900), IMPL, MODEL, PROJECT, "").await.unwrap();
}

async fn phases(ai: &AiStore, task: &str) -> Vec<(String, String, Option<String>)> {
    ai.phase_history(task).await.unwrap().into_iter().map(|r| (r.from, r.to, r.failure)).collect()
}

#[test]
fn the_database_table_and_the_job_manager_table_are_the_same() {
    for from in ALL_PHASES {
        for to in ALL_PHASES {
            assert_eq!(from.can_follow(to), phase_follows(phase_name(from), phase_name(to)), "{from:?} -> {to:?}");
        }
    }
}

#[tokio::test]
async fn a_job_goes_through_every_state_and_each_change_is_in_the_database() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let (s, r) = (dir.path().join("s"), dir.path().join("r"));
    put(&ai, 1, "t-ok", true).await;
    let out = Runner::new(ai.clone()).run(job("t-ok", script(dir.path(), "ok", DONE, &s, &r))).await.unwrap();
    assert_eq!(out, Finished::Succeeded(json!({"ok": true})));
    let h = phases(&ai, "t-ok").await;
    let seen: Vec<&str> = h.iter().map(|(_, to, _)| to.as_str()).collect();
    assert_eq!(seen, ["preparing_model", "loading", "running", "finishing", "succeeded"]);
    let state = ai.job_state("t-ok").await.unwrap().unwrap();
    assert_eq!((state.phase.as_str(), state.class.as_str(), state.attempts), ("succeeded", "background", 1));
    assert_eq!((lines(&s), lines(&r)), (1, 1));
}

#[tokio::test]
async fn without_the_users_acceptance_the_worker_never_starts() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let (s, r) = (dir.path().join("s"), dir.path().join("r"));
    put(&ai, 1, "t-lic", false).await;
    let out = Runner::new(ai.clone()).run(job("t-lic", script(dir.path(), "w", DONE, &s, &r))).await.unwrap();
    assert_eq!(out, Finished::Failed(FailureKind::LicenseMissing));
    assert_eq!(lines(&s), 0, "no process was started");
    let state = ai.job_state("t-lic").await.unwrap().unwrap();
    assert_eq!((state.phase.as_str(), state.failure.as_deref()), ("failed", Some("license_missing")));
}

#[tokio::test]
async fn crash_out_of_memory_timeout_and_cancel_are_recorded() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let (s, r) = (dir.path().join("s"), dir.path().join("r"));
    let cases: [(&str, &str, FailureKind); 3] =
        [("t-crash", "exit 3", FailureKind::WorkerCrash), ("t-oom", "kill -9 $$", FailureKind::OutOfMemory), ("t-slow", "sleep 30", FailureKind::Timeout)];
    for (n, (task, body, kind)) in cases.into_iter().enumerate() {
        put(&ai, 10 + u32::try_from(n).unwrap(), task, true).await;
        let mut j = job(task, script(dir.path(), task, body, &s, &r));
        j.deadline = Duration::from_millis(600);
        let out = Runner::new(ai.clone()).run(j).await.unwrap();
        assert_eq!(out, Finished::Failed(kind), "{task}");
        let state = ai.job_state(task).await.unwrap().unwrap();
        assert_eq!((state.phase.as_str(), state.failure.as_deref()), ("failed", Some(cfa4_ai_runner::failure_name(kind))), "{task}");
    }
    put(&ai, 20, "t-cancel", true).await;
    let j = job("t-cancel", script(dir.path(), "c", "sleep 30", &s, &r));
    let flag = j.cancel.clone();
    let run = tokio::spawn({
        let runner = Runner::new(ai.clone());
        async move { runner.run(j).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    flag.store(true, Ordering::SeqCst);
    assert_eq!(run.await.unwrap().unwrap(), Finished::Cancelled);
    assert_eq!(ai.job_state("t-cancel").await.unwrap().unwrap().phase, "cancelled");
}

#[tokio::test]
async fn eight_runners_on_one_attempt_start_the_worker_once() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let (s, r) = (dir.path().join("s"), dir.path().join("r"));
    put(&ai, 1, "t-race", true).await;
    let worker = script(dir.path(), "w", DONE, &s, &r);
    let mut handles = Vec::new();
    for _ in 0..8 {
        let (runner, j) = (Runner::new(ai.clone()), job("t-race", worker.clone()));
        handles.push(tokio::spawn(async move { runner.run(j).await }));
    }
    let mut won = 0;
    for h in handles {
        match h.await.unwrap().unwrap() {
            Finished::Succeeded(_) => won += 1,
            Finished::AlreadyClaimed { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(won, 1);
    assert_eq!((lines(&s), lines(&r)), (1, 1), "one process, one run");
}

/// Kill the supervisor at every point of a run: the worker has run at most once for the attempt,
/// and after the restart the job is settled and can be started again as a new attempt.
#[tokio::test]
async fn a_kill_at_any_point_runs_the_worker_at_most_once_per_attempt() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let points = [(Step::Licence, 0usize), (Step::Start, 0), (Step::Run, 0), (Step::Finish, 1)];
    for (n, (step, runs_before_kill)) in points.into_iter().enumerate() {
        let task = format!("t-kill-{n}");
        let (s, r) = (dir.path().join(format!("s{n}")), dir.path().join(format!("r{n}")));
        put(&ai, 30 + u32::try_from(n).unwrap(), &task, true).await;
        let worker = script(dir.path(), &task, DONE, &s, &r);
        let mut dying = Runner::new(ai.clone());
        dying.stop_before = Some(step);
        let err = dying.run(job(&task, worker.clone())).await.unwrap_err();
        assert!(matches!(err, RunnerError::Stopped(x) if x == step), "{step:?}");
        assert_eq!(lines(&r), runs_before_kill, "{step:?}: runs before the kill");
        // a second runner cannot take the attempt over: it is claimed
        let again = Runner::new(ai.clone()).run(job(&task, worker.clone())).await.unwrap();
        assert!(matches!(again, Finished::AlreadyClaimed { .. }), "{step:?}: {again:?}");
        assert_eq!(lines(&r), runs_before_kill, "{step:?}: still no second run");
        // the restart settles it and opens attempt 2
        let done = Runner::new(ai.clone()).recover().await.unwrap();
        assert!(done.iter().any(|d| d.task_id == task && d.restarted), "{step:?}: {done:?}");
        let state = ai.job_state(&task).await.unwrap().unwrap();
        assert_eq!((state.phase.as_str(), state.attempts), ("pending", 2), "{step:?}");
        let out = Runner::new(ai.clone()).run(job(&task, worker)).await.unwrap();
        assert!(matches!(out, Finished::Succeeded(_)), "{step:?}: {out:?}");
        assert_eq!(lines(&r), runs_before_kill + 1, "{step:?}: attempt 2 ran once");
    }
}

#[tokio::test]
async fn attempts_are_bounded() {
    let Some((_db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let (s, r) = (dir.path().join("s"), dir.path().join("r"));
    put(&ai, 1, "t-bound", true).await;
    let worker = script(dir.path(), "w", DONE, &s, &r);
    for round in 1..=3 {
        let mut dying = Runner::new(ai.clone());
        dying.stop_before = Some(Step::Run);
        dying.run(job("t-bound", worker.clone())).await.unwrap_err();
        let done = Runner::new(ai.clone()).recover().await.unwrap();
        assert_eq!(done.iter().any(|d| d.restarted), round < 3, "round {round}");
    }
    let state = ai.job_state("t-bound").await.unwrap().unwrap();
    assert_eq!((state.phase.as_str(), state.attempts, state.failure.as_deref()), ("failed", 3, Some("worker_crash")));
}

#[tokio::test]
async fn a_database_outage_is_an_error_value_and_the_job_is_settled_afterwards() {
    let Some((db, store)) = setup().await else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let (s, r) = (dir.path().join("s"), dir.path().join("r"));
    put(&ai, 1, "t-out", true).await;
    let worker = script(dir.path(), "w", "sleep 1\nprintf '%s\\n' '{\"type\":\"result\",\"output\":{}}'", &s, &r);
    let run = tokio::spawn({
        let runner = Runner::new(ai.clone());
        let j = job("t-out", worker.clone());
        async move { runner.run(j).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(ai.job_state("t-out").await.unwrap().unwrap().phase, "running");
    db.stop();
    let err = run.await.unwrap().unwrap_err();
    assert!(matches!(err, RunnerError::Store(_)), "{err:?}");
    assert!(db.start_again(), "the database comes back");
    // the job is where the database last saw it; the restart settles it and runs it again
    assert_eq!(ai.job_state("t-out").await.unwrap().unwrap().phase, "running");
    let done = Runner::new(ai.clone()).recover().await.unwrap();
    assert!(done.iter().any(|d| d.task_id == "t-out" && d.restarted), "{done:?}");
    let out = Runner::new(ai.clone()).run(job("t-out", worker)).await.unwrap();
    assert!(matches!(out, Finished::Succeeded(_)), "{out:?}");
    assert_eq!(ai.job_state("t-out").await.unwrap().unwrap().attempts, 2);
}
