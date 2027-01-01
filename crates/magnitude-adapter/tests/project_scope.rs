//! AC-18 (plan 10.4, K-20): project scope lifecycle against a FAKE service, no real model.
//! A project switch must stop the service (its in-memory cache dies), and the next project gets a
//! new process and a data/cache directory of its own.

mod common;

use std::sync::Arc;

use cfa4_ai_runtime_api::*;
use cfa4_magnitude_adapter::*;
use common::*;
use tokio_util::sync::CancellationToken;

async fn ask(rt: &MagnitudeRuntime, job: &str, text: &str) -> Result<String, RuntimeError> {
    match rt.submit(request(job, "m", text), CancellationToken::new()).await?.output {
        InferenceOutput::Text { content } => Ok(content),
        other => panic!("unexpected output {other:?}"),
    }
}

fn parse(s: &str) -> serde_json::Value {
    serde_json::from_str(s).unwrap()
}

#[tokio::test]
async fn scoped_runtime_needs_a_project_before_it_starts() {
    let rt = MagnitudeRuntime::new(setup("ps-none")).with_project_scope();
    assert!(matches!(rt.start(config()).await, Err(RuntimeError::InvalidRequest(_))));
    // the refused start left the runtime startable
    rt.switch_project("a").await.unwrap();
    rt.start(config()).await.expect("starts once a project is bound");
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn switching_project_stops_the_service_and_the_cache_does_not_survive() {
    let rt = MagnitudeRuntime::new(setup("ps-switch")).with_project_scope();
    assert_eq!(rt.switch_project("proj-a").await.unwrap(), ProjectSwitch { previous: None, stopped_instance: false });
    rt.start(config()).await.unwrap();
    assert_eq!(ask(&rt, "j1", "remember:k").await.unwrap(), "ok");
    let a = parse(&ask(&rt, "j2", "recall:k").await.unwrap());
    assert_eq!((a["mem"].as_bool(), a["disk"].as_bool()), (Some(true), Some(true)));

    // The same project again: nothing happens, the process and its cache stay.
    assert_eq!(rt.switch_project("proj-a").await.unwrap(), ProjectSwitch { previous: Some("proj-a".into()), stopped_instance: false });
    assert_eq!(parse(&ask(&rt, "j3", "recall:k").await.unwrap())["pid"], a["pid"]);

    // Another project: the service stops, inference is unavailable until `start`.
    let sw = rt.switch_project("proj-b").await.unwrap();
    assert_eq!(sw, ProjectSwitch { previous: Some("proj-a".into()), stopped_instance: true });
    assert_eq!(rt.current_project().as_deref(), Some("proj-b"));
    assert!(matches!(ask(&rt, "j4", "recall:k").await, Err(RuntimeError::RuntimeUnavailable)));
    assert_eq!(rt.health().await.unwrap().state, RuntimeState::Stopped);

    // A new instance for project b: new process, new home, no cache of project a.
    rt.start(config()).await.unwrap();
    let b = parse(&ask(&rt, "j5", "recall:k").await.unwrap());
    assert_ne!(b["pid"], a["pid"], "a new process");
    assert_ne!(b["home"], a["home"], "its own data directory");
    assert_eq!((b["mem"].as_bool(), b["disk"].as_bool()), (Some(false), Some(false)), "project a's cache is not visible");

    // Back to project a: again a new process (the memory cache is gone); the model of project b did not leak either.
    rt.switch_project("proj-a").await.unwrap();
    rt.start(config()).await.unwrap();
    let a2 = parse(&ask(&rt, "j6", "recall:k").await.unwrap());
    assert_ne!(a2["pid"], a["pid"]);
    assert_eq!(a2["mem"].as_bool(), Some(false), "the in-memory cache died with the old process");
    assert_eq!(a2["home"], a["home"], "a project keeps its own directory");
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn switching_cancels_jobs_in_flight_and_drops_model_admissions() {
    let rt = MagnitudeRuntime::new(setup("ps-jobs")).with_project_scope().with_registry(Arc::new(StubRegistry { other: ModelState::Ready }));
    rt.switch_project("a").await.unwrap();
    rt.start(config()).await.unwrap();
    rt.load_model(&"m".into(), None, CancellationToken::new()).await.unwrap();
    let rt = Arc::new(rt);
    let r2 = rt.clone();
    let slow = tokio::spawn(async move { r2.submit(request("slow1", "m", "slow"), CancellationToken::new()).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let t = std::time::Instant::now();
    rt.switch_project("b").await.unwrap();
    let res = slow.await.unwrap();
    assert!(matches!(res, Err(RuntimeError::Cancelled | RuntimeError::EngineCrashed(_) | RuntimeError::RuntimeUnavailable)), "{res:?}");
    assert!(t.elapsed() < std::time::Duration::from_secs(10), "the slow job did not hold the switch");

    // Admissions do not survive the switch: the model must be loaded again for project b.
    rt.start(config()).await.unwrap();
    let e = rt.submit(request("j1", "m", "hi"), CancellationToken::new()).await.unwrap_err();
    assert!(matches!(e, RuntimeError::InvalidRequest(_)), "{e:?}");
    rt.load_model(&"m".into(), None, CancellationToken::new()).await.unwrap();
    rt.submit(request("j2", "m", "hi"), CancellationToken::new()).await.unwrap();
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn hostile_project_ids_are_refused_and_cannot_escape_the_data_dir() {
    let rt = MagnitudeRuntime::new(setup("ps-hostile")).with_project_scope();
    for bad in ["", "a\nb", "a\0b", &"x".repeat(65)] {
        assert!(matches!(rt.switch_project(bad).await, Err(RuntimeError::InvalidRequest(_))), "{bad:?}");
    }
    assert_eq!(rt.current_project(), None);
    // `../x` is a valid id, but it is hex-encoded into the directory name: the service's HOME stays inside the data dir.
    rt.switch_project("../x").await.unwrap();
    rt.start(config()).await.unwrap();
    let h = parse(&ask(&rt, "j1", "recall:k").await.unwrap());
    let home = h["home"].as_str().unwrap().to_string();
    assert!(home.contains("/data/projects/p-2e2e2f78"), "{home}");
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unscoped_runtime_keeps_its_old_behaviour() {
    let rt = MagnitudeRuntime::new(setup("ps-off"));
    rt.start(config()).await.unwrap();
    let h = parse(&ask(&rt, "j1", "recall:k").await.unwrap());
    assert!(!h["home"].as_str().unwrap().contains("projects"));
    rt.shutdown().await.unwrap();
}
