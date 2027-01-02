//! Audio master plan 18, S3: the stem packages in the model manager.

use std::fs;
use std::path::PathBuf;

use cfa4_ai_models::convert::Converted;
use cfa4_ai_models::{Sha256Hex, sha256_file};
use cfa4_audio_pipeline::StemModel;
use serde_json::{Value, json};

use crate::{EngineError, Session};

fn setup(tag: &str) -> (Session, PathBuf) {
    let dir = std::env::temp_dir().join(format!("cfa4-stems-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("store")).unwrap();
    let mut s = Session::default();
    s.execute("models.chooseStore", json!({"path": dir.join("store")})).unwrap();
    let store = crate::models::open_store(&s, 0, "test").unwrap();
    (s, store.staging_dir())
}

/// Conversion folders as `models.convert` leaves them, with stand-in outputs.
fn conversions(staging: &std::path::Path, model: StemModel) -> Vec<String> {
    let mut ids = Vec::new();
    for (i, source) in model.source_files().iter().enumerate() {
        let id = format!("convert-{i}");
        let dir = staging.join(&id);
        fs::create_dir_all(&dir).unwrap();
        let output = dir.join("model.safetensors");
        fs::write(&output, source.name).unwrap();
        let (sha256, size_bytes) = sha256_file(&output).unwrap();
        let done = Converted {
            output: PathBuf::from("/somewhere/else"),
            source_sha256: Sha256Hex::parse(source.sha256).unwrap(),
            sha256,
            size_bytes,
            tensors: 1,
            shared: Vec::new(),
            dropped: Vec::new(),
            torch: "2.14.1".into(),
        };
        fs::write(dir.join("conversion.json"), serde_json::to_string(&done).unwrap()).unwrap();
        ids.push(id);
    }
    ids
}

fn entry(s: &mut Session, id: &str) -> Value {
    let list = s.execute("models.stems.list", json!({"store": 0})).unwrap();
    list["entries"].as_array().unwrap().iter().find(|e| e["id"] == id).unwrap().clone()
}

#[test]
fn only_the_user_installs_and_allows_a_stem_model() {
    let (mut s, staging) = setup("install");
    let ids = conversions(&staging, StemModel::V1Small);
    let params = json!({"model": "stem-fission-v1-small", "store": 0, "conversions": ids});
    let before = entry(&mut s, "stem-fission-v1-small");
    assert_eq!((&before["installed"], &before["accepted"], &before["approved"]), (&json!(false), &json!(false), &json!(false)));
    assert!(matches!(s.execute("models.stems.install", params.clone()), Err(EngineError::HumanOnly(_))));

    let short = json!({"model": "stem-fission-v1-small", "store": 0, "conversions": ["convert-0"]});
    assert!(s.execute_human("models.stems.install", short).is_err());
    let wrong = json!({"model": "stem-fission-v1-large", "store": 0, "conversions": params["conversions"]});
    assert!(s.execute_human("models.stems.install", wrong).is_err());

    s.execute_human("models.stems.install", params.clone()).unwrap();
    assert_eq!(entry(&mut s, "stem-fission-v1-small")["installed"], true);
    assert!(!staging.join("convert-0").exists(), "the used conversions are removed");

    let record = before["record"].clone();
    s.execute_human("models.license.accept", json!({"record": record})).unwrap();
    s.execute_human("models.run.approve", json!({"record": record, "module": "audio.separate"})).unwrap();
    let after = entry(&mut s, "stem-fission-v1-small");
    assert_eq!((&after["accepted"], &after["approved"]), (&json!(true), &json!(true)));
    // the approval belongs to this package's weights only
    assert_eq!(entry(&mut s, "stem-fission-v1-large")["approved"], false);
}
