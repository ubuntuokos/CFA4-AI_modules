use std::fs;
use std::sync::{Arc, Mutex};

use cfa4_ai_provider_nvidia::Snapshot;
use serde_json::json;

use crate::Session;
use crate::models_catalog::CatalogJournal;

fn tmp(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("cfa4-catalog-cmd-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

const GOOD: &str = r#"{"format":"cfa4-catalog-snapshot","version":1,"provider":"nvidia_build","generated_at":"2026-12-01T08:00:00Z","entries":[
 {"upstream_id":"example-org/sample-asr","display_name":"Sample ASR","version":"1.0","tasks":["asr"],"languages":["en","hu"]},
 {"upstream_id":"example-org/sample-llm","display_name":"Sample LLM","tasks":["chat"]}]}"#;

fn write(dir: &std::path::Path, body: &str) -> String {
    let f = dir.join("snap.json");
    fs::write(&f, body).unwrap();
    f.to_string_lossy().into_owned()
}

#[test]
fn import_then_list_with_provenance_and_unknowns() {
    let mut s = Session::default();
    assert_eq!(s.execute("models.catalog.list", json!({})).unwrap()["imported"], false);
    let d = tmp("ok");
    let r = s.execute("models.catalog.import", json!({"path": write(&d, GOOD)})).unwrap();
    assert_eq!(r["entries"], 2);
    assert_eq!(r["persisted"], false);
    assert!(r["note"].as_str().unwrap().contains("memory"));
    let l = s.execute("models.catalog.list", json!({"staleDays": 1})).unwrap();
    assert_eq!(l["total"], 2);
    let fresh = s.execute("models.catalog.list", json!({"staleDays": 36500})).unwrap();
    assert_eq!(fresh["entries"][0]["stale"], false);
    let e = &l["entries"][0];
    assert_eq!(e["key"], "nvidia-build/example-org/sample-asr");
    assert_eq!(e["state"], "discovered");
    assert_eq!(e["stale"], true); // older than one day
    assert_eq!(e["sourceSha256"], r["sha256"]);
    assert!(l["entries"][1]["languages"].is_null() && l["entries"][1]["license"].is_null());
    let f = s.execute("models.catalog.list", json!({"task": "asr"})).unwrap();
    assert_eq!(f["entries"].as_array().unwrap().len(), 1);
    assert_eq!(s.execute("models.catalog.list", json!({"text": "LLM"})).unwrap()["entries"].as_array().unwrap().len(), 1);
}

#[test]
fn a_bad_snapshot_changes_nothing() {
    let mut s = Session::default();
    let d = tmp("bad");
    s.execute("models.catalog.import", json!({"path": write(&d, GOOD)})).unwrap();
    for body in [r#"{"format":"x"}"#, &GOOD.replace("\"version\":\"1.0\"", "\"version\":\"1.0\",\"download_url\":\"https://example.org/m\""), "not json", ""] {
        assert!(s.execute("models.catalog.import", json!({"path": write(&d, body)})).is_err());
    }
    assert!(s.execute("models.catalog.import", json!({"path": d.join("missing.json").to_string_lossy()})).is_err());
    assert_eq!(s.execute("models.catalog.list", json!({})).unwrap()["total"], 2);
}

#[test]
fn bad_parameters_are_errors_not_panics() {
    let mut s = Session::default();
    assert!(s.execute("models.catalog.import", json!({})).is_err());
    assert!(s.execute("models.catalog.import", json!({"path": "relative/snap.json"})).is_err());
    assert!(s.execute("models.catalog.list", json!({"staleDays": 0})).is_err());
    assert!(s.execute("models.catalog.list", json!({"staleDays": 99999999})).is_err());
}

struct Rec(Mutex<Vec<usize>>, bool);
impl CatalogJournal for Rec {
    fn record(&self, snap: &Snapshot) -> Result<(), String> {
        if self.1 {
            return Err("down".into());
        }
        self.0.lock().unwrap().push(snap.entries.len());
        Ok(())
    }
}

#[test]
fn the_journal_gets_a_good_snapshot_and_its_failure_is_not_fatal() {
    let d = tmp("journal");
    let mut s = Session::default();
    let ok = Arc::new(Rec(Mutex::new(Vec::new()), false));
    s.model_catalog.journal = Some(ok.clone());
    let r = s.execute("models.catalog.import", json!({"path": write(&d, GOOD)})).unwrap();
    assert_eq!(r["persisted"], true);
    assert_eq!(*ok.0.lock().unwrap(), vec![2]);
    // a bad snapshot never reaches the journal
    assert!(s.execute("models.catalog.import", json!({"path": write(&d, "{}")})).is_err());
    assert_eq!(ok.0.lock().unwrap().len(), 1);
    // a failing journal: the import still works, in memory, and says so
    s.model_catalog.journal = Some(Arc::new(Rec(Mutex::new(Vec::new()), true)));
    let r = s.execute("models.catalog.import", json!({"path": write(&d, GOOD)})).unwrap();
    assert_eq!(r["persisted"], false);
    assert!(r["note"].as_str().unwrap().contains("down"));
    assert_eq!(s.execute("models.catalog.list", json!({})).unwrap()["total"], 2);
}

#[test]
fn the_catalogue_commands_cannot_download_or_install() {
    // The catalogue commands carry no store, no file and no network parameter.
    let specs: Vec<_> = crate::models_catalog::commands().into_iter().map(|c| c.params).collect();
    for p in specs {
        for banned in ["store", "download", "url", "hash", "accept"] {
            assert!(!p.contains(banned), "{p} names `{banned}`");
        }
    }
}

// AC-29: the installed worker manifests are a catalogue source, without any imported snapshot.
#[test]
fn installed_worker_manifests_are_listed_and_bad_ones_reported() {
    let d = std::env::temp_dir().join(format!("cfa4-installed-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let good = "manifest_version = 2\n[capability]\nid = \"AU-010\"\nimpl = \"tts-piper\"\nversion = \"0.1.0\"\n\
                [runtime]\nkind = \"onnx\"\n[io]\ninputs = []\noutputs = []\n[resources]\n[license]\n";
    std::fs::write(d.join("good.toml"), good).unwrap();
    std::fs::write(d.join("bad.toml"), "nonsense").unwrap();
    let mut s = Session::default();
    s.model_catalog.manifest_dirs = Some(vec![d.clone()]);
    let l = s.execute("models.catalog.list", json!({})).unwrap();
    assert_eq!(l["installed"][0]["implementation"], "tts-piper");
    assert_eq!(l["skippedManifests"].as_array().unwrap().len(), 1);
    let none = s.execute("models.catalog.list", json!({"task": "AI-091"})).unwrap();
    assert_eq!(none["installed"].as_array().unwrap().len(), 0);
    let _ = std::fs::remove_dir_all(&d);
}
