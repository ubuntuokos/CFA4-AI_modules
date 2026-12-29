//! Contract tests any adapter must also pass (run here against the scripted mock).
#![cfg(feature = "mock")]

use std::{path::PathBuf, time::Duration};

use cfa4_ai_runtime_api::mock::{MockFactory, MockRuntime, StreamScript};
use cfa4_ai_runtime_api::*;
use tokio_util::sync::CancellationToken;

fn config() -> RuntimeConfig {
    RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu],
        default_device: None,
        max_parallel_jobs: 1,
        max_resident_models: 1,
        memory_reserve_percent: 10,
        allow_cpu_fallback: true,
        local_only: true,
        startup_timeout: Duration::from_secs(5),
        shutdown_timeout: Duration::from_secs(5),
    }
}

fn request() -> InferenceRequest {
    InferenceRequest {
        job_id: "j1".into(),
        model_id: "m1".into(),
        task: InferenceTask::TextGeneration,
        input: InferenceInput::Text { prompt: "hi".into() },
        options: InferenceOptions {
            max_output_tokens: Some(16),
            temperature: Some(0.5),
            top_p: Some(0.9),
            seed: None,
            stop_sequences: vec![],
            stream: true,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Interactive,
        deadline_ms: Some(1000),
        trace_id: "t1".into(),
    }
}

#[tokio::test]
async fn lifecycle_start_health_shutdown() {
    let rt = MockRuntime::new(StreamScript::Complete);
    let h = rt.start(config()).await.unwrap();
    assert_eq!(h.state, RuntimeState::Ready);
    rt.shutdown().await.unwrap();
    assert_eq!(rt.health().await.unwrap().state, RuntimeState::Stopped);
    // A second start after Stopped is an explicit user enable and is allowed.
    assert!(rt.start(config()).await.is_ok());
}

#[tokio::test]
async fn start_refuses_non_local_config() {
    let rt = MockRuntime::new(StreamScript::Complete);
    let mut c = config();
    c.local_only = false;
    assert!(matches!(rt.start(c).await, Err(RuntimeError::SecurityRejected(_))));
}

#[tokio::test]
async fn complete_stream_assembles_text_and_final() {
    let rt = MockRuntime::new(StreamScript::Complete);
    rt.start(config()).await.unwrap();
    let s = rt.submit_stream(request(), CancellationToken::new()).await.unwrap();
    let r = collect_stream("j1".into(), s, 1024).await.unwrap();
    assert_eq!(r.output, InferenceOutput::Text { content: "hello".into() });
    assert_eq!(r.finish_reason, FinishReason::Completed);
}

#[tokio::test]
async fn silent_end_is_not_success() {
    let rt = MockRuntime::new(StreamScript::SilentEnd);
    let s = rt.submit_stream(request(), CancellationToken::new()).await.unwrap();
    assert!(collect_stream("j1".into(), s, 1024).await.is_err());
}

#[tokio::test]
async fn stream_error_is_propagated_and_oversize_is_rejected() {
    let rt = MockRuntime::new(StreamScript::Fail);
    let s = rt.submit_stream(request(), CancellationToken::new()).await.unwrap();
    assert!(matches!(collect_stream("j1".into(), s, 1024).await, Err(RuntimeError::EngineCrashed(_))));
    let rt = MockRuntime::new(StreamScript::Complete);
    let s = rt.submit_stream(request(), CancellationToken::new()).await.unwrap();
    assert!(matches!(collect_stream("j1".into(), s, 3).await, Err(RuntimeError::ResourceRejected(_))));
}

#[tokio::test]
async fn cancelled_token_is_refused_and_fallback_is_recorded() {
    let rt = MockRuntime::new(StreamScript::Complete);
    let t = CancellationToken::new();
    t.cancel();
    assert_eq!(rt.submit(request(), t).await.unwrap_err(), RuntimeError::Cancelled);
    let r = rt.submit(request(), CancellationToken::new()).await.unwrap();
    assert_eq!(r.device_requested, Some(DevicePreference::Auto));
    assert_eq!(r.device_used.as_deref(), Some("cpu0"));
}

#[tokio::test]
async fn factory_probe_and_create() {
    let f = MockFactory;
    assert!(f.probe().await.unwrap().available);
    assert!(f.create(config()).await.is_ok());
    let mut bad = config();
    bad.max_parallel_jobs = 0;
    assert!(f.create(bad).await.is_err());
    let _: PathBuf = PathBuf::new();
}

#[tokio::test]
async fn a_runtime_without_a_compile_step_says_so() {
    let rt = MockRuntime::new(StreamScript::Complete);
    rt.start(config()).await.unwrap();
    let got = rt.compile_model(&"m".to_owned(), None, CancellationToken::new()).await;
    assert!(matches!(got, Err(RuntimeError::AdapterIncompatible(_))));
}
