//! The data sheet and the tensor list, over a real store and a fake journal.

use std::sync::{Arc, Mutex};

use cfa4_ai_models::{ModelRecord, StoreLocation, sha256_file};
use serde_json::{Value, json};

use crate::Session;
use crate::models::{FileDetail, InstalledFile, InstalledModel, ModelDetails, ModelJournal, SavedAcceptance, SavedModels, attach_journal};

#[derive(Default)]
struct Db {
    models: Mutex<Vec<InstalledModel>>,
    stored: Mutex<Vec<FileDetail>>,
}

impl ModelJournal for Db {
    fn store_chosen(&self, _root: &str) {}
    fn accepted(&self, _a: &SavedAcceptance) {}
    fn imported(&self, _record: &ModelRecord, _root: &str) {}
    fn moved(&self, _sha256: &str, _from: &str, _to: &str) {}
    fn list(&self) -> Result<Vec<InstalledModel>, String> {
        Ok(self.models.lock().unwrap().clone())
    }
    fn details(&self, _key: &str) -> Result<ModelDetails, String> {
        Ok(ModelDetails { source_url: "https://example.org/m".into(), files: self.stored.lock().unwrap().clone() })
    }
}

/// A safetensors file with two tensors.
fn weights() -> Vec<u8> {
    let header = br#"{"enc.weight":{"dtype":"F32","shape":[2,2],"data_offsets":[0,16]},"dec.bias":{"dtype":"F16","shape":[3],"data_offsets":[16,22]}}"#;
    let mut out = (header.len() as u64).to_le_bytes().to_vec();
    out.extend_from_slice(header);
    out.extend_from_slice(&[0u8; 22]);
    out
}

/// A GGUF file with one Q8_0 tensor of 64 elements.
fn gguf_weights() -> Vec<u8> {
    fn text(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    let mut out = b"GGUF".to_vec();
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&1u64.to_le_bytes()); // tensors
    out.extend_from_slice(&1u64.to_le_bytes()); // metadata entries
    text(&mut out, "general.architecture");
    out.extend_from_slice(&8u32.to_le_bytes()); // string
    text(&mut out, "llama");
    text(&mut out, "t");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&32u64.to_le_bytes());
    out.extend_from_slice(&2u64.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes()); // Q8_0
    out.extend_from_slice(&0u64.to_le_bytes());
    out.resize(out.len().next_multiple_of(32) + 68, 0);
    out
}

fn assert_gguf_sheet(d: &Value) {
    assert_eq!(d["verdict"], "clean", "{d}");
    assert_eq!(d["tensorCount"], 1);
    assert_eq!(d["parameterCount"], 64);
    assert_eq!(d["dtypes"], json!({"Q8_0": 1}));
}

#[test]
fn the_data_sheet_reads_a_single_gguf_file_from_its_header() {
    let (mut s, _db) = session("gguf-single", &[("model.gguf", &gguf_weights())]);
    assert_gguf_sheet(&details(&mut s));
}

#[test]
fn a_broken_gguf_header_is_not_clean() {
    let (mut s, _db) = session("gguf-broken", &[("model.gguf", b"GGUF")]);
    let d = details(&mut s);
    assert_eq!(d["verdict"], "incomplete", "{d}");
}

#[test]
fn the_data_sheet_reads_a_stored_gguf_inspection() {
    // The file itself is unreadable, so the values can only come from the stored inspection.
    let (mut s, db) = session("gguf-stored", &[("model.gguf", b"not a model")]);
    let bytes = gguf_weights();
    let report = cfa4_ai_models::gguf::inspect_reader(bytes.as_slice(), bytes.len() as u64).unwrap();
    db.stored.lock().unwrap().push(FileDetail { file_name: "model.gguf".into(), shard_no: None, inspection: Some(serde_json::to_value(report).unwrap()) });
    assert_gguf_sheet(&details(&mut s));
}

fn session(name: &str, files: &[(&str, &[u8])]) -> (Session, Arc<Db>) {
    let dir = std::env::temp_dir().join(format!("cfa4-card-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.canonicalize().unwrap().to_string_lossy().to_string();
    let store = StoreLocation::choose(std::path::Path::new(&root), 0).unwrap();
    let mut listed = Vec::new();
    for (file_name, bytes) in files {
        let temp = store.staging_dir().join("t");
        std::fs::write(&temp, bytes).unwrap();
        let (sha, _) = sha256_file(&temp).unwrap();
        let target = store.store_path(&sha);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::rename(&temp, target).unwrap();
        listed.push(InstalledFile { sha256: sha.as_str().into(), file_name: (*file_name).into(), size_bytes: bytes.len() as u64, stores: vec![root.clone()] });
    }
    let db = Arc::new(Db::default());
    *db.models.lock().unwrap() =
        vec![InstalledModel { id: "a/b@v1".into(), family: "f".into(), revision: "v1".into(), state: "installed".into(), files: listed }];
    let mut s = Session::default();
    attach_journal(&mut s, db.clone(), SavedModels { stores: vec![root], acceptances: Vec::new(), behaviours: Vec::new() }).unwrap();
    (s, db)
}

fn details(s: &mut Session) -> Value {
    s.execute("models.installed", json!({"key": "a/b@v1"})).unwrap()["models"][0]["details"].clone()
}

#[test]
fn the_data_sheet_reads_a_single_file_from_its_header() {
    let (mut s, _db) = session("single", &[("model.safetensors", &weights())]);
    let d = details(&mut s);
    assert_eq!(d["verdict"], "clean");
    assert_eq!(d["tensorCount"], 2);
    assert_eq!(d["parameterCount"], 7);
    assert_eq!(d["dtypes"], json!({"F16": 1, "F32": 1}));
    assert_eq!(d["sourceUrl"], "https://example.org/m");
    let all = s.execute("models.installed", json!({})).unwrap();
    assert!(all["models"][0].get("details").is_none());
}

#[test]
fn findings_name_the_file_and_an_unread_weights_file_is_not_clean() {
    let (mut s, db) = session("findings", &[("model.safetensors", &weights()), ("config.json", b"{}"), ("m.gguf", b"GGUF")]);
    // Without its stored copy the GGUF file cannot be read, so nothing inspected it.
    {
        let model = db.models.lock().unwrap()[0].clone();
        let gguf = model.files.iter().find(|f| f.file_name == "m.gguf").unwrap();
        let store = StoreLocation::choose(std::path::Path::new(&gguf.stores[0]), 0).unwrap();
        std::fs::remove_file(store.store_path(&cfa4_ai_models::Sha256Hex::parse(&gguf.sha256).unwrap())).unwrap();
    }
    let d = details(&mut s);
    assert_eq!(d["verdict"], Value::Null, "the GGUF file was never inspected");
    assert_eq!(d["parameterCount"], Value::Null);
    *db.stored.lock().unwrap() = vec![FileDetail {
        file_name: "config.json".into(),
        shard_no: None,
        inspection: Some(json!({"verdict": "suspicious", "findings": [{"id": "x", "severity": "high", "description": "`_target_` names code"}]})),
    }];
    let d = details(&mut s);
    assert_eq!(d["verdict"], "suspicious");
    assert_eq!(d["findings"], json!([{"file": "config.json", "severity": "high", "description": "`_target_` names code"}]));
}

#[test]
fn the_tensor_list_is_searched_by_name() {
    let (mut s, _db) = session("tensors", &[("model.safetensors", &weights())]);
    let all = s.execute("models.tensors", json!({"key": "a/b@v1"})).unwrap();
    assert_eq!((all["total"].as_u64(), all["matched"].as_u64()), (Some(2), Some(2)));
    let one = s.execute("models.tensors", json!({"key": "a/b@v1", "search": "ENC"})).unwrap();
    assert_eq!(one["matched"], 1);
    assert_eq!(one["tensors"], json!([{"file": "model.safetensors", "name": "enc.weight", "dtype": "F32", "shape": [2, 2]}]));
    assert!(s.execute("models.tensors", json!({"key": "a/other"})).is_err());
    assert!(s.execute("models.tensors", json!({"key": "a/b@v1", "search": "x".repeat(300)})).is_err());
}

#[test]
fn a_store_says_whether_it_can_hard_link() {
    let (mut s, _db) = session("links", &[]);
    assert_eq!(s.execute("models.stores", json!({})).unwrap()["stores"][0]["hardlinks"], true);
}
