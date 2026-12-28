use serde_json::json;

use crate::{EngineError, Session};

fn record(weights: &str) -> serde_json::Value {
    json!({
        "id": "test/model", "family": "test", "revision": "v1.0",
        "source": {"url": "https://example.org/m", "trust": "canonical", "status": "ok"},
        "license": {"weights": weights, "dataset": "MIT", "code": "MIT", "dependencies": "MIT"},
        "artifacts": [{"file_name": "model.onnx", "format": "onnx", "sha256": "c".repeat(64), "size_bytes": 10, "precision": null, "quantization": null}],
        "capabilities": ["audio.vad"], "state": "discovered", "vram_mib": null, "ram_mib": null
    })
}

#[test]
fn run_approval_is_human_only_and_separate_from_the_licence() {
    let mut s = Session::default();
    let r = record("MIT");
    for c in ["models.run.approve", "models.run.revoke"] {
        assert!(matches!(s.execute(c, json!({"record": r, "module": "audio.vad"})), Err(EngineError::HumanOnly(_))), "{c}");
    }
    assert_eq!(s.prefs.model_run_approvals.iter().count(), 0);
    // Registering or checking the licence creates no approval.
    let st = s.execute("models.run.status", json!({"record": r, "module": "audio.vad"})).unwrap();
    assert_eq!(st["approved"], false);
    let ok = s.execute_human("models.run.approve", json!({"record": r, "module": "audio.vad"})).unwrap();
    assert_eq!((ok["approved"].clone(), ok["new"].clone()), (json!(true), json!(true)));
    assert_eq!(s.execute_human("models.run.approve", json!({"record": r, "module": "audio.vad"})).unwrap()["new"], false);
    let st = s.execute("models.run.status", json!({"record": r, "module": "audio.vad"})).unwrap();
    assert_eq!(st["approved"], true);
    assert_eq!(st["approvals"].as_array().map(Vec::len), Some(1));
    assert_eq!(s.execute("models.run.status", json!({"record": r, "module": "other"})).unwrap()["approved"], false);
    assert_eq!(s.execute_human("models.run.revoke", json!({"record": r, "module": "audio.vad"})).unwrap()["revoked"], true);
    assert_eq!(s.prefs.model_run_approvals.iter().count(), 0);
}

#[test]
fn unaccepted_unclear_terms_and_bad_input_refuse_the_approval() {
    let mut s = Session::default();
    let unclear = record("unknown");
    assert!(s.execute_human("models.run.approve", json!({"record": unclear, "module": "audio.vad"})).is_err());
    assert!(s.execute_human("models.license.accept", json!({"record": unclear})).is_ok());
    assert!(s.execute_human("models.run.approve", json!({"record": unclear, "module": "audio.vad"})).is_ok());
    for bad in [json!({"record": unclear}), json!({"record": unclear, "module": "A B"}), json!({"module": "m"})] {
        assert!(s.execute_human("models.run.approve", bad).is_err());
    }
    // Another weights hash is not approved.
    let mut other = unclear.clone();
    other["artifacts"][0]["sha256"] = json!("d".repeat(64));
    assert_eq!(s.execute("models.run.status", json!({"record": other, "module": "audio.vad"})).unwrap()["approved"], false);
}
