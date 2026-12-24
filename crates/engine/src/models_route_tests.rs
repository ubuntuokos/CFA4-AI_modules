use std::fs;
use std::path::{Path, PathBuf};

use cfa4_ai_models::{Sha256Hex, StoreLocation, sha256_reader};
use serde_json::{Value, json};

use crate::Session;

const CAP: &str = "audio.align.en";

fn tmp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("cfa4-route-cmd-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

/// A GGUF header padded to the smallest size the import accepts; `n` makes the hash distinct.
fn gguf(n: u8) -> Vec<u8> {
    let mut v = b"GGUF\x03\0\0\0".to_vec();
    v.resize(24, n);
    v
}

fn manifest(dir: &Path, name: &str, sha: &str) {
    let text = format!(
        r#"manifest_version = 5
[capability]
id = "AU-037"
impl = "{name}"
version = "0.1.0"
languages = ["en"]
[runtime]
kind = "onnx"
[io]
[resources]
vram_mb = {{ any = 0 }}
[license]
[[weights]]
file = "m/model.gguf"
sha256 = "{sha}"
[[paths]]
id = "cpu"
reference = true
provider = "cpu"
vram_mb = {{ any = 0 }}
ram_mb = 64
validated = {{ device = "x", date = "2026-12-01", profile = "minimum" }}
"#
    );
    fs::write(dir.join(format!("{name}.toml")), text).unwrap();
}

/// A session with two installed workers, `a` and `b`; only the model of `b` is in the store.
fn session(tag: &str) -> (Session, StoreLocation, [Sha256Hex; 2]) {
    let root = tmp(tag);
    let (workers, store) = (root.join("workers"), root.join("store"));
    fs::create_dir_all(&workers).unwrap();
    fs::create_dir_all(&store).unwrap();
    let store = StoreLocation::choose(&store, 0).unwrap();
    let hashes = [1, 2].map(|n| sha256_reader(gguf(n).as_slice()).unwrap().0);
    manifest(&workers, "a", hashes[0].as_str());
    manifest(&workers, "b", hashes[1].as_str());
    put(&store.store_path(&hashes[1]), &gguf(2));
    let mut s = Session::default();
    s.model_catalog.manifest_dirs = Some(vec![workers]);
    s.prefs.model_stores = vec![store.root().to_string_lossy().into_owned()];
    (s, store, hashes)
}

fn put(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn explain(s: &mut Session) -> Value {
    s.execute("ai.route.explain", json!({"capability": CAP, "language": "en-US"})).unwrap()
}

fn codes(v: &Value) -> Vec<(String, String)> {
    let text = |c: &Value, k: &str| c[k].as_str().unwrap().to_owned();
    v["candidates"].as_array().unwrap().iter().map(|c| (text(c, "implementation"), text(c, "code"))).collect()
}

fn pairs(list: [(&str, &str); 2]) -> Vec<(String, String)> {
    list.map(|(a, b)| (a.to_owned(), b.to_owned())).to_vec()
}

#[test]
fn explain_reads_the_stores_and_changes_nothing() {
    let (mut s, store, _) = session("explain");
    // an area that is not there must not be created by a question (AC-30)
    fs::remove_dir(store.quarantine_dir()).unwrap();
    let before = s.prefs.clone();
    let v = explain(&mut s);
    assert_eq!(v["chosen"], "b");
    assert_eq!(codes(&v), pairs([("b", "runnable"), ("a", "model_missing")]));
    assert_eq!(v["skippedManifests"], json!([]));
    assert!(!store.quarantine_dir().exists());
    assert_eq!(s.prefs, before);
    assert_eq!(s.tasks.held(), 0);
    assert!(s.tasks.tasks().is_empty());
}

#[test]
fn a_pin_is_honoured_without_a_substitute_and_an_excluded_one_is_not_chosen() {
    let (mut s, ..) = session("prefer");
    let r = s.execute("ai.route.prefer", json!({"capability": CAP, "implementation": "a"})).unwrap();
    assert_eq!(r["pinned"], "a");
    let v = explain(&mut s);
    assert_eq!((&v["chosen"], &v["pinned"]), (&Value::Null, &json!("a")));
    assert_eq!(codes(&v), pairs([("a", "model_missing"), ("b", "other_pinned")]));

    let r = s.execute("ai.route.prefer", json!({"capability": CAP, "implementation": "a", "exclude": true})).unwrap();
    assert_eq!((&r["pinned"], &r["excluded"]), (&Value::Null, &json!(["a"])));
    s.execute("ai.route.prefer", json!({"capability": CAP, "implementation": "b", "exclude": true})).unwrap();
    let v = explain(&mut s);
    assert_eq!(v["chosen"], Value::Null);
    assert_eq!(codes(&v), pairs([("a", "excluded"), ("b", "excluded")]));

    s.execute("ai.route.prefer", json!({"capability": CAP, "implementation": null})).unwrap();
    assert!(s.prefs.model_routes.is_empty());
    assert_eq!(explain(&mut s)["chosen"], "b");
}

#[test]
fn quarantine_and_project_only_terms_keep_a_model_from_running() {
    let (mut s, store, [_, b]) = session("states");
    let mut rec = crate::silence::vad_record().unwrap();
    rec.artifacts.truncate(1);
    rec.artifacts.iter_mut().for_each(|a| a.sha256 = b.clone());
    assert!(s.prefs.model_acceptances.accept(&rec, cfa4_ai_models::Scope::Project("p".into()), 1, "w"));
    assert_eq!(codes(&explain(&mut s))[0], ("b".to_owned(), "model_needs_acceptance".to_owned()));
    fs::rename(store.store_path(&b), store.quarantine_dir().join(b.as_str())).unwrap();
    let v = explain(&mut s);
    assert_eq!(v["chosen"], Value::Null);
    assert!(codes(&v).contains(&("b".to_owned(), "model_blocked".to_owned())), "{v}");
}

#[test]
fn bad_parameters_are_errors_not_panics() {
    let (mut s, ..) = session("bad");
    for p in [json!({}), json!({"capability": ""}), json!({"capability": "x".repeat(200)}), json!({"capability": CAP, "language": 1})] {
        assert!(s.execute("ai.route.explain", p).is_err());
    }
    for p in [
        json!({"capability": CAP}),
        json!({"capability": CAP, "implementation": "nope"}),
        json!({"capability": "audio.other", "implementation": "a"}),
        json!({"capability": CAP, "implementation": "a", "exclude": "yes"}),
    ] {
        assert!(s.execute("ai.route.prefer", p).is_err());
    }
    assert!(s.prefs.model_routes.is_empty());
}
