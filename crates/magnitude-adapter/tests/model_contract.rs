//! AC-02 contract tests for `load_model` / `unload_model` on the adapter, against a FAKE service
//! and a stub registry. They prove the admission contract (states, errors, caps, lifecycle), not
//! that weights reach memory: a real GGUF is Blocked (`docs/development/deferred-physical-tests.md`).

mod common;

use std::sync::Arc;

use cfa4_ai_runtime_api::*;
use cfa4_magnitude_adapter::*;
use common::*;
use tokio_util::sync::CancellationToken;

fn rt(tag: &str, other: ModelState) -> MagnitudeRuntime {
    MagnitudeRuntime::new(setup(tag)).with_registry(Arc::new(StubRegistry { other }))
}

#[tokio::test]
async fn load_returns_resident_is_idempotent_and_unload_is_strict() {
    let rt = rt("mc-basic", ModelState::Ready);
    rt.start(config()).await.unwrap();
    let st = rt.load_model(&"m".into(), None, CancellationToken::new()).await.unwrap();
    assert_eq!(st.state, ModelState::Resident);
    // loading the same model again neither fails nor takes a second slot
    assert_eq!(rt.load_model(&"m".into(), None, CancellationToken::new()).await.unwrap().state, ModelState::Resident);
    rt.unload_model(&"m".into()).await.unwrap();
    // unloading what is not loaded is an error, never a silent success
    assert!(matches!(rt.unload_model(&"m".into()).await, Err(RuntimeError::InvalidRequest(_))));
    assert!(matches!(rt.unload_model(&"never".into()).await, Err(RuntimeError::InvalidRequest(_))));
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_resident_cap_follows_the_config_and_a_slot_frees_on_unload() {
    let rt = rt("mc-cap", ModelState::Ready);
    rt.start(config()).await.unwrap(); // max_resident_models = 1
    rt.load_model(&"m1".into(), None, CancellationToken::new()).await.unwrap();
    assert!(matches!(rt.load_model(&"m2".into(), None, CancellationToken::new()).await, Err(RuntimeError::ResourceRejected(_))));
    rt.unload_model(&"m1".into()).await.unwrap();
    rt.load_model(&"m2".into(), None, CancellationToken::new()).await.unwrap();
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unfit_model_is_refused_and_not_admitted() {
    for (state, want) in [
        (ModelState::LicensePending, "license"),
        (ModelState::HashMismatch, "integrity"),
        (ModelState::MissingFiles, "integrity"),
        (ModelState::Incompatible { reason: "x".into() }, "incompatible"),
        (ModelState::ResourceInsufficient { reason: "x".into() }, "resources"),
    ] {
        let rt = rt("mc-unfit", state.clone());
        rt.start(config()).await.unwrap();
        let err = rt.load_model(&"other".into(), None, CancellationToken::new()).await.unwrap_err();
        let ok = matches!(
            (&err, want),
            (RuntimeError::LicenseRequired(_), "license")
                | (RuntimeError::ModelIntegrity(_), "integrity")
                | (RuntimeError::ModelIncompatible(_), "incompatible")
                | (RuntimeError::ResourceRejected(_), "resources")
        );
        assert!(ok, "{state:?} -> {err:?}");
        assert!(rt.submit(request("j", "other", "hi"), CancellationToken::new()).await.is_err(), "not admitted: {state:?}");
        rt.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn admissions_end_with_the_service_and_loading_needs_a_ready_runtime() {
    let rt = rt("mc-life", ModelState::Ready);
    assert!(matches!(rt.load_model(&"m".into(), None, CancellationToken::new()).await, Err(RuntimeError::RuntimeUnavailable)), "not started");
    rt.start(config()).await.unwrap();
    rt.load_model(&"m".into(), None, CancellationToken::new()).await.unwrap();
    rt.shutdown().await.unwrap();
    assert!(matches!(rt.load_model(&"m".into(), None, CancellationToken::new()).await, Err(RuntimeError::RuntimeUnavailable)), "stopped");
    // a restart does not bring the admission back
    rt.start(config()).await.unwrap();
    assert!(matches!(rt.submit(request("j", "m", "hi"), CancellationToken::new()).await, Err(RuntimeError::InvalidRequest(_))));
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_cancelled_load_is_refused_before_anything_is_admitted() {
    let rt = rt("mc-cancel", ModelState::Ready);
    rt.start(config()).await.unwrap();
    let c = CancellationToken::new();
    c.cancel();
    assert!(matches!(rt.load_model(&"m".into(), None, c).await, Err(RuntimeError::Cancelled)));
    assert!(rt.submit(request("j", "m", "hi"), CancellationToken::new()).await.is_err());
    rt.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_a_registry_load_and_unload_say_they_are_not_available() {
    let rt = MagnitudeRuntime::new(setup("mc-noreg"));
    rt.start(config()).await.unwrap();
    assert!(matches!(rt.load_model(&"m".into(), None, CancellationToken::new()).await, Err(RuntimeError::AdapterIncompatible(_))));
    assert!(matches!(rt.unload_model(&"m".into()).await, Err(RuntimeError::AdapterIncompatible(_))));
    rt.shutdown().await.unwrap();
}
