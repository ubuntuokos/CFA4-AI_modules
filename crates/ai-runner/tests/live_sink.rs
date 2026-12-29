// SPDX-License-Identifier: GPL-3.0-or-later
//! The live `AiJobSink` (N3d) on a real PostgreSQL: a delegated request becomes an `ai.job` row and runs through the
//! runner with scripted `/bin/sh` workers. The sink is called from outside the runtime, as the synchronous port needs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cfa4_ai_jobs::{AiJobSpec, JobClass, JobProfile};
use cfa4_ai_runner::live_sink::{JobResolver, LiveAiJobSink, ResolvedJob};
use cfa4_ai_runner::{Finished, RunnerError};
use cfa4_ai_store::{AiStore, NewAiJob};
use cfa4_ai_workers::{Timeouts, WorkerCommand};
use cfa4_store::testdb::setup;
use cfa4_workforce::{AiJobDelegationPort, DelegatedAiJobRequest, DelegationStatus, sha256_hex};
use cfa4_workforce_ai::ai_job::{AiJobDelegation, AiJobSink, JobExtras, SinkOutcome, spec_for};
use serde_json::json;

const MODEL: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const INPUT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const IMPL: &str = "align-wav2vec2";
const CAP: &str = "audio.align.en";
const PROJECT: &str = "project-1";

fn request(key: &str) -> DelegatedAiJobRequest {
    DelegatedAiJobRequest {
        workplan_id: "wp-1".into(),
        step_id: format!("step-{key}"),
        graph_digest: sha256_hex(b"graph"),
        idempotency_key: sha256_hex(key.as_bytes()),
        correlation_id: "corr-1".into(),
        causation_id: "cause-1".into(),
        selected_candidate_id: "cand-1".into(),
        decision_digest: sha256_hex(b"decision"),
        payload_ref: "ref-align".into(),
        agent_manifest_id: "assistant".into(),
        handoff_depth: 1,
        human_only: false,
        capability: CAP.into(),
        implementation: IMPL.into(),
        job_class: Some("background".into()),
        seed: Some(7),
        device: None,
        language: Some("en".into()),
    }
}

/// Scripted worker: every start appends a line to `starts`; `body` is the shell text after the request line.
fn script(dir: &Path, name: &str, body: &str, starts: &Path) -> WorkerCommand {
    let path: PathBuf = dir.join(format!("{name}.sh"));
    let text = format!("echo s >> '{}'\nprintf '%s\\n' '{{\"type\":\"ready\",\"protocol\":1}}'\nread line\n{body}\n", starts.display());
    std::fs::write(&path, text).unwrap();
    WorkerCommand { program: "/bin/sh".into(), args: vec![path.display().to_string()], env: vec![] }
}

const DONE: &str = "printf '%s\\n' '{\"type\":\"result\",\"output\":{\"ok\":true}}'";

struct Fixed {
    worker: WorkerCommand,
    seed: u64,
    class: JobClass,
    refuse: bool,
}

impl JobResolver for Fixed {
    fn resolve(&self, spec: &AiJobSpec, _extras: &JobExtras) -> Result<ResolvedJob, String> {
        if self.refuse {
            return Err("no model for this capability".into());
        }
        Ok(ResolvedJob {
            profile: JobProfile {
                capability: spec.capability.clone(),
                implementation: spec.implementation.clone(),
                class: self.class,
                seed: self.seed,
                params: json!({}),
                model_sha256: MODEL.into(),
                input_sha256: INPUT.into(),
                ram_bytes: 1 << 20,
                cpu_milli: 1000,
                vram_bytes: None,
                vendor: None,
            },
            project_ref: PROJECT.into(),
            worker: self.worker.clone(),
            timeouts: Timeouts { ready: Duration::from_secs(5), grace: Duration::from_millis(300) },
            deadline: Duration::from_secs(10),
            input: json!({"x": 1}),
        })
    }
}

fn fixed(worker: WorkerCommand) -> Fixed {
    Fixed { worker, seed: 7, class: JobClass::Background, refuse: false }
}

fn lines(p: &Path) -> usize {
    std::fs::read_to_string(p).map(|s| s.lines().count()).unwrap_or(0)
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap()
}

async fn accept(ai: &AiStore) {
    ai.accept_license("0190a000-0000-7000-8000-000000000900", IMPL, MODEL, PROJECT, "").await.unwrap();
}

/// Wait until the job has left every running phase.
fn settled(rt: &tokio::runtime::Runtime, ai: &AiStore, task: &str) -> String {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let phase = rt.block_on(ai.job_state(task)).unwrap().map(|s| s.phase);
        match phase.as_deref() {
            Some("succeeded" | "failed" | "cancelled") => return phase.unwrap_or_default(),
            _ if Instant::now() > until => panic!("job {task} did not settle: {phase:?}"),
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn wait_idle(sink: &LiveAiJobSink<Fixed>) {
    let until = Instant::now() + Duration::from_secs(20);
    while sink.load() != (0, 0) {
        assert!(Instant::now() < until, "the sink did not become idle");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_delegated_request_is_stored_and_runs_once() {
    let rt = rt();
    let Some((_db, store)) = rt.block_on(setup()) else { return };
    let ai = AiStore::new(store);
    rt.block_on(accept(&ai));
    let dir = tempfile::tempdir().unwrap();
    let starts = dir.path().join("s");
    let seen: Arc<Mutex<Vec<(String, bool)>>> = Arc::default();
    let observer = {
        let seen = seen.clone();
        Arc::new(move |task: &str, r: &Result<Finished, RunnerError>| seen.lock().unwrap().push((task.to_owned(), matches!(r, Ok(Finished::Succeeded(_))))))
    };
    let sink = LiveAiJobSink::with_observer(rt.handle().clone(), ai.clone(), fixed(script(dir.path(), "ok", DONE, &starts)), observer);
    let mut port = AiJobDelegation::new(sink);
    let req = request("one");
    let task = spec_for(&req).unwrap().task_id;

    let ack = port.submit_ai_job(&req).unwrap();
    assert_eq!(ack.status, DelegationStatus::Accepted, "{ack:?}");
    assert_eq!(settled(&rt, &ai, &task), "succeeded");
    let job = rt.block_on(ai.job_for_task(&task)).unwrap().unwrap();
    assert_eq!((job.capability.as_str(), job.implementation.as_str()), (CAP, IMPL));
    assert_eq!(job.route_decision["source"], "workforce");
    assert_eq!(job.route_decision["decisionDigest"], sha256_hex(b"decision"));
    assert_eq!(rt.block_on(ai.job_state(&task)).unwrap().unwrap().class, "background");

    // The same request again: accepted, not run again (by the adapter and, past a restart, by the database).
    assert_eq!(port.submit_ai_job(&req).unwrap().status, DelegationStatus::Accepted);
    let mut fresh = LiveAiJobSink::new(rt.handle().clone(), ai.clone(), fixed(script(dir.path(), "ok2", DONE, &starts)));
    let spec = spec_for(&req).unwrap();
    let extras = JobExtras {
        job_class: req.job_class.clone(),
        seed: req.seed,
        device: None,
        language: req.language.clone(),
        idempotency_key: req.idempotency_key.clone(),
    };
    assert_eq!(fresh.submit(spec, extras), SinkOutcome::Accepted);
    wait_idle(&fresh);
    assert_eq!(lines(&starts), 1, "the worker started once");
    wait_idle_port(&port);
    assert_eq!(*seen.lock().unwrap(), vec![(task, true)]);
}

fn wait_idle_port(port: &AiJobDelegation<LiveAiJobSink<Fixed>>) {
    let until = Instant::now() + Duration::from_secs(20);
    while port.sink().load() != (0, 0) {
        assert!(Instant::now() < until, "the sink did not become idle");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn what_the_resolver_cannot_describe_or_contradicts_is_rejected_and_not_stored() {
    let rt = rt();
    let Some((_db, store)) = rt.block_on(setup()) else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let starts = dir.path().join("s");
    let w = script(dir.path(), "w", DONE, &starts);
    let cases: [(Fixed, &str); 3] = [
        (Fixed { refuse: true, ..fixed(w.clone()) }, "no model for this capability"),
        (Fixed { seed: 8, ..fixed(w.clone()) }, "another seed"),
        (Fixed { class: JobClass::Final, ..fixed(w.clone()) }, "another job class"),
    ];
    for (n, (resolver, text)) in cases.into_iter().enumerate() {
        let mut port = AiJobDelegation::new(LiveAiJobSink::new(rt.handle().clone(), ai.clone(), resolver));
        let req = request(&format!("bad{n}"));
        let ack = port.submit_ai_job(&req).unwrap();
        assert_eq!(ack.status, DelegationStatus::Rejected, "{ack:?}");
        assert!(ack.reason.unwrap_or_default().contains(text), "case {n}");
        assert!(rt.block_on(ai.job_for_task(&spec_for(&req).unwrap().task_id)).unwrap().is_none(), "nothing was stored");
    }
    assert_eq!(lines(&starts), 0, "no worker was started");
}

#[test]
fn a_job_without_the_users_acceptance_fails_as_recorded_and_never_starts_the_worker() {
    let rt = rt();
    let Some((_db, store)) = rt.block_on(setup()) else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let starts = dir.path().join("s");
    let mut port = AiJobDelegation::new(LiveAiJobSink::new(rt.handle().clone(), ai.clone(), fixed(script(dir.path(), "w", DONE, &starts))));
    let req = request("nolic");
    assert_eq!(port.submit_ai_job(&req).unwrap().status, DelegationStatus::Accepted);
    let task = spec_for(&req).unwrap().task_id;
    assert_eq!(settled(&rt, &ai, &task), "failed");
    let state = rt.block_on(ai.job_state(&task)).unwrap().unwrap();
    assert_eq!(state.failure.as_deref(), Some("license_missing"));
    assert_eq!(lines(&starts), 0);
}

#[test]
fn a_busy_slot_queues_the_next_job_in_order() {
    let rt = rt();
    let Some((_db, store)) = rt.block_on(setup()) else { return };
    let ai = AiStore::new(store);
    rt.block_on(accept(&ai));
    let dir = tempfile::tempdir().unwrap();
    let starts = dir.path().join("s");
    let slow = format!("sleep 1\n{DONE}");
    let mut port = AiJobDelegation::new(LiveAiJobSink::new(rt.handle().clone(), ai.clone(), fixed(script(dir.path(), "slow", &slow, &starts))));
    let (first, second) = (request("q1"), request("q2"));
    assert_eq!(port.submit_ai_job(&first).unwrap().status, DelegationStatus::Accepted);
    let ack = port.submit_ai_job(&second).unwrap();
    assert_eq!(ack.status, DelegationStatus::WaitingAdmission, "{ack:?}");
    assert_eq!(port.sink().load().1, 1);
    // The queued job is already in the database, still pending.
    let task2 = spec_for(&second).unwrap().task_id;
    assert_eq!(rt.block_on(ai.job_state(&task2)).unwrap().unwrap().phase, "pending");
    assert_eq!(settled(&rt, &ai, &spec_for(&first).unwrap().task_id), "succeeded");
    assert_eq!(settled(&rt, &ai, &task2), "succeeded");
    assert_eq!(lines(&starts), 2);
}

#[test]
fn a_pending_job_left_by_a_restart_is_picked_up_when_it_is_sent_again() {
    let rt = rt();
    let Some((_db, store)) = rt.block_on(setup()) else { return };
    let ai = AiStore::new(store);
    rt.block_on(accept(&ai));
    let dir = tempfile::tempdir().unwrap();
    let starts = dir.path().join("s");
    let req = request("left");
    let spec = spec_for(&req).unwrap();
    let (_, uuid, _) = AiJobSpec::parse_task_id(&spec.task_id).unwrap();
    rt.block_on(ai.put_job(&NewAiJob {
        id: uuid,
        task_id: spec.task_id.clone(),
        capability: CAP.into(),
        implementation: IMPL.into(),
        route_decision: json!({}),
    }))
    .unwrap();
    let mut port = AiJobDelegation::new(LiveAiJobSink::new(rt.handle().clone(), ai.clone(), fixed(script(dir.path(), "ok", DONE, &starts))));
    assert_eq!(port.submit_ai_job(&req).unwrap().status, DelegationStatus::Accepted);
    assert_eq!(settled(&rt, &ai, &spec.task_id), "succeeded");
    assert_eq!(lines(&starts), 1);
}

#[test]
fn cancel_stops_a_running_job_and_the_end_is_recorded() {
    let rt = rt();
    let Some((_db, store)) = rt.block_on(setup()) else { return };
    let ai = AiStore::new(store);
    rt.block_on(accept(&ai));
    let dir = tempfile::tempdir().unwrap();
    let starts = dir.path().join("s");
    let mut port = AiJobDelegation::new(LiveAiJobSink::new(rt.handle().clone(), ai.clone(), fixed(script(dir.path(), "long", "sleep 30", &starts))));
    let req = request("cancel");
    let task = spec_for(&req).unwrap().task_id;
    assert_eq!(port.submit_ai_job(&req).unwrap().status, DelegationStatus::Accepted);
    let until = Instant::now() + Duration::from_secs(10);
    while lines(&starts) == 0 {
        assert!(Instant::now() < until, "the worker did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(port.sink().cancel(&task));
    assert!(!port.sink().cancel("nope"));
    assert_eq!(settled(&rt, &ai, &task), "cancelled");
}

#[test]
fn called_from_inside_the_runtime_it_refuses_instead_of_panicking() {
    let rt = rt();
    let Some((_db, store)) = rt.block_on(setup()) else { return };
    let ai = AiStore::new(store);
    let dir = tempfile::tempdir().unwrap();
    let starts = dir.path().join("s");
    let mut sink = LiveAiJobSink::new(rt.handle().clone(), ai, fixed(script(dir.path(), "w", DONE, &starts)));
    let req = request("inside");
    let spec = spec_for(&req).unwrap();
    let extras = JobExtras { job_class: None, seed: None, device: None, language: None, idempotency_key: req.idempotency_key.clone() };
    let out = rt.block_on(async move { sink.submit(spec, extras) });
    assert!(matches!(out, SinkOutcome::Rejected { .. }), "{out:?}");
    assert_eq!(lines(&starts), 0);
}
