//! Gate TR-F1: a tiny model trains on the CPU in CI, can be paused, stopped, killed and resumed,
//! and a resumed run ends with the same bytes as an uninterrupted one (AC-01, AC-08, AC-11).
//!
//! The reference worker (`python/cfa4_train/ref_worker.py`) needs only the Python standard library.
//! The interpreter is `CFA4_TRAIN_PYTHON`, else the repository's `.venv` (R6.6). Without one the
//! tests say so and skip; `CFA4_TRAIN_REQUIRE=1` (CI) turns the skip into a failure.

use std::path::{Path, PathBuf};
use std::time::Duration;

use cfa4_ai_train::{Checkpoint, Event, RunState, SessionConfig, TrainError, TrainSession, WorkerCommand};
use serde_json::json;

const TICK: Duration = Duration::from_millis(200);

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn python() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CFA4_TRAIN_PYTHON") {
        return Some(PathBuf::from(p));
    }
    let venv = repo().join(".venv/bin/python");
    venv.exists().then_some(venv)
}

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cfa4-train-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    dir
}

fn config(py: &Path, dir: PathBuf, total: u64, sleep_ms: u64) -> SessionConfig {
    let script = repo().join("python/cfa4_train/ref_worker.py");
    SessionConfig {
        worker: WorkerCommand::new(py, ["-I".to_owned(), script.display().to_string()]),
        run_dir: dir,
        job_id: "job".into(),
        run_id: "run".into(),
        seed: 42,
        total_steps: total,
        checkpoint_every: 20,
        params: json!({ "sleep_ms": sleep_ms }),
        handshake_timeout: Duration::from_secs(20),
        idle_timeout: Duration::from_secs(30),
    }
}

/// Drive a session until `done` says stop; every checkpoint event is collected.
fn drive(s: &mut TrainSession, mut done: impl FnMut(&mut TrainSession, &Event) -> bool) -> Vec<Event> {
    let mut seen = Vec::new();
    for _ in 0..3000 {
        if let Some(e) = s.next_event(TICK).expect("event") {
            let stop = done(s, &e);
            seen.push(e);
            if stop {
                return seen;
            }
        }
    }
    panic!("the run did not finish: {} events", seen.len());
}

fn last_checkpoint(events: &[Event]) -> Checkpoint {
    events.iter().rev().find_map(|e| if let Event::Checkpoint(c) = e { Some(c.clone()) } else { None }).expect("a checkpoint")
}

macro_rules! need_python {
    () => {
        match python() {
            Some(p) => p,
            None => {
                assert!(
                    std::env::var("CFA4_TRAIN_REQUIRE").ok().as_deref() != Some("1"),
                    "CFA4_TRAIN_REQUIRE=1 but no Python (set CFA4_TRAIN_PYTHON or create .venv)"
                );
                eprintln!("skipped: no Python interpreter (CFA4_TRAIN_PYTHON or .venv)");
                return;
            }
        }
    };
}

/// The reference result: 60 steps without any interruption.
fn uninterrupted(py: &Path, name: &str) -> (Checkpoint, Vec<Event>) {
    let mut s = TrainSession::start(&config(py, tmp(name), 60, 0), None).expect("start");
    let events = drive(&mut s, |_, e| matches!(e, Event::Finished { .. }));
    assert_eq!(s.state(), RunState::Completed);
    (last_checkpoint(&events), events)
}

#[test]
fn a_run_trains_checkpoints_and_finishes() {
    let py = need_python!();
    let (last, events) = uninterrupted(&py, "plain");
    assert_eq!(last.step, 60);
    let steps: Vec<u64> = events.iter().filter_map(|e| if let Event::Checkpoint(c) = e { Some(c.step) } else { None }).collect();
    assert_eq!(steps, [20, 40, 60]);
    let losses: Vec<f64> = events.iter().filter_map(|e| if let Event::Progress { loss, .. } = e { Some(*loss) } else { None }).collect();
    assert_eq!(losses.len(), 60);
    let (first, last_loss) = (losses.iter().take(5).sum::<f64>() / 5.0, losses.iter().rev().take(5).sum::<f64>() / 5.0);
    assert!(last_loss < first, "the model learns: {first} -> {last_loss}");
}

#[test]
fn pause_and_resume_end_with_the_same_bytes_as_an_uninterrupted_run() {
    let py = need_python!();
    let (reference, _) = uninterrupted(&py, "ref-pause");
    let mut s = TrainSession::start(&config(&py, tmp("paused"), 60, 3), None).expect("start");
    let mut asked = false;
    let events = drive(&mut s, |s, e| {
        if let Event::Progress { step, .. } = e
            && *step >= 15
            && !asked
        {
            asked = true;
            s.request_pause().expect("pause");
        }
        matches!(e, Event::Paused { .. })
    });
    assert_eq!(s.state(), RunState::Paused);
    let paused = last_checkpoint(&events);
    assert!((15..60).contains(&paused.step));
    assert!(s.next_event(TICK).is_err(), "a paused run produces no more events");
    let from = s.run_dir().latest_valid().expect("scan").expect("a valid checkpoint");
    assert_eq!(from, paused);
    drop(s);
    let mut r = TrainSession::start(&config(&py, tmp("resumed"), 60, 0), Some(&from)).expect("resume");
    let events = drive(&mut r, |_, e| matches!(e, Event::Finished { step: 60 }));
    let end = last_checkpoint(&events);
    assert_eq!(end.step, 60);
    assert_eq!(end.weights_sha256, reference.weights_sha256, "weights equal an uninterrupted run");
    assert_eq!(end.optimizer_sha256, reference.optimizer_sha256, "optimizer state equals it too");
}

#[test]
fn a_killed_worker_loses_nothing_that_was_committed() {
    let py = need_python!();
    let (reference, _) = uninterrupted(&py, "ref-kill");
    let dir = tmp("killed");
    let mut s = TrainSession::start(&config(&py, dir.clone(), 60, 3), None).expect("start");
    drive(&mut s, |_, e| matches!(e, Event::Checkpoint(c) if c.step == 20));
    s.kill();
    assert_eq!(s.state(), RunState::Stopped);
    let from = s.run_dir().latest_valid().expect("scan").expect("the step-20 checkpoint survives");
    assert_eq!(from.step, 20);
    drop(s);
    let mut r = TrainSession::start(&config(&py, dir, 60, 0), Some(&from)).expect("resume after a crash");
    let events = drive(&mut r, |_, e| matches!(e, Event::Finished { .. }));
    assert_eq!(last_checkpoint(&events).weights_sha256, reference.weights_sha256);
}

#[test]
fn stop_leaves_no_new_checkpoint_and_a_tampered_one_is_refused() {
    let py = need_python!();
    let dir = tmp("stopped");
    let mut s = TrainSession::start(&config(&py, dir.clone(), 60, 3), None).expect("start");
    let events = drive(&mut s, |s, e| {
        if matches!(e, Event::Progress { step: 25, .. }) {
            s.request_stop().expect("stop");
        }
        matches!(e, Event::Stopped)
    });
    assert_eq!(s.state(), RunState::Stopped);
    assert_eq!(s.run_dir().latest_valid().expect("scan").map(|c| c.step), Some(20));
    assert!(!events.iter().any(|e| matches!(e, Event::Paused { .. } | Event::Finished { .. })));
    let good = s.run_dir().latest_valid().expect("scan").expect("one");
    drop(s);
    std::fs::OpenOptions::new().append(true).open(&good.weights_path).and_then(|mut f| std::io::Write::write_all(&mut f, b"x")).expect("tamper");
    match TrainSession::start(&config(&py, dir, 60, 0), Some(&good)) {
        Err(TrainError::Checkpoint(_)) => {}
        other => panic!("a changed checkpoint must be refused, got {:?}", other.map(|_| ())),
    }
}

fn sh(script: &str) -> SessionConfig {
    SessionConfig {
        worker: WorkerCommand::new("/bin/sh", ["-c", script]),
        run_dir: tmp("hostile"),
        job_id: "j".into(),
        run_id: "r".into(),
        seed: 1,
        total_steps: 10,
        checkpoint_every: 5,
        params: json!({}),
        handshake_timeout: Duration::from_millis(1500),
        idle_timeout: Duration::from_secs(5),
    }
}

#[test]
fn a_hostile_or_broken_worker_ends_only_its_own_run() {
    for (script, what) in [
        ("echo 'not json'; sleep 5", "garbage"),
        (r#"echo '{"type":"progress","step":1,"total_steps":10,"loss":1,"lr":1,"tokens_per_s":0,"extra":1}'; sleep 5"#, "unknown field"),
        ("head -c 3000000 /dev/zero | tr '\\0' 'a'; sleep 5", "over-long line"),
        ("echo oops >&2; exit 3", "early exit"),
        ("sleep 5", "silence"),
    ] {
        let started = std::time::Instant::now();
        let result = TrainSession::start(&sh(script), None);
        assert!(result.is_err(), "{what} must fail the start");
        assert!(started.elapsed() < Duration::from_secs(4), "{what}: the worker is not waited for");
    }
}

#[test]
fn a_worker_that_breaks_the_order_fails_the_run() {
    // ready, then `finished` although no checkpoint was written
    let script =
        r#"read a; echo '{"type":"ready","protocol":1,"worker":"x","version":"1","features":[]}'; read b; echo '{"type":"finished","step":10}'; sleep 5"#;
    let mut s = TrainSession::start(&sh(script), None).expect("handshake");
    let err = s.next_event(Duration::from_secs(2)).expect_err("finished without a checkpoint");
    assert!(matches!(err, TrainError::Protocol(_)), "{err}");
    assert_eq!(s.state(), RunState::Failed);
}
