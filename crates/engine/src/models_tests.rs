use std::fs;

use cfa4_ai_models::{Sha256Hex, sha256_reader};
use serde_json::json;

use crate::Session;

fn tmp(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("cfa4-models-cmd-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn choose_list_and_move_on_explicit_commands() {
    let mut s = Session::default();
    let (a, b) = (tmp("a"), tmp("b"));
    let ia = s.execute("models.chooseStore", json!({"path": a})).unwrap()["index"].as_u64().unwrap();
    let ib = s.execute("models.chooseStore", json!({"path": b})).unwrap()["index"].as_u64().unwrap();
    let listed = s.execute("models.stores", json!({})).unwrap();
    assert_eq!(listed["chosen"], true);
    assert!(listed["stores"].as_array().unwrap().len() >= 2);
    // A model in store a, moved to store b only by the explicit command.
    let data = b"weights";
    let h: Sha256Hex = sha256_reader(&data[..]).unwrap().0;
    let src = a.canonicalize().unwrap().join("cfa4-models").join(&h.as_str()[..2]);
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join(h.as_str()), data).unwrap();
    s.execute("models.moveModel", json!({"hash": h.as_str(), "from": ia, "to": ib})).unwrap();
    assert!(!src.join(h.as_str()).exists());
    assert!(b.canonicalize().unwrap().join("cfa4-models").join(&h.as_str()[..2]).join(h.as_str()).is_file());
}

#[test]
fn bad_parameters_are_errors_not_panics() {
    let mut s = Session::default();
    assert!(s.execute("models.chooseStore", json!({})).is_err());
    assert!(s.execute("models.chooseStore", json!({"path": "relative/dir"})).is_err());
    assert!(s.execute("models.moveModel", json!({"hash": "nope", "from": 0, "to": 1})).is_err());
    assert!(s.execute("models.moveModel", json!({"hash": "a".repeat(64), "from": 9999, "to": 9998})).is_err());
    for p in [
        json!({}),
        json!({"model": "x", "ramGb": -1, "cpuCores": 8}),
        json!({"model": "x", "ramGb": 16, "cpuCores": 0}),
        json!({"model": "x", "ramGb": 16, "cpuCores": 8, "vramGb": "big"}),
        json!({"model": "x", "kind": "weird", "ramGb": 16, "cpuCores": 8}),
    ] {
        assert!(s.execute("models.fit", p).is_err());
    }
}

#[test]
fn fit_is_unknown_for_an_unknown_model_and_not_applicable_for_other_kinds() {
    let mut s = Session::default();
    let r = s.execute("models.fit", json!({"model": "no-such-model-zzzz-9999", "ramGb": 16, "cpuCores": 8, "vramGb": 12})).unwrap();
    assert_eq!(r["verdict"], json!("Unknown"));
    let r = s.execute("models.fit", json!({"model": "anything", "kind": "other", "ramGb": 16, "cpuCores": 8})).unwrap();
    assert_eq!(r["verdict"], json!("NotApplicable"));
}

#[test]
fn nothing_is_chosen_by_default_in_a_new_session_listing_suggests_only() {
    let mut s = Session::default();
    let r = s.execute("models.stores", json!({})).unwrap();
    assert!(r["suggested"].is_null() || r["suggested"].as_str().unwrap().ends_with("cfa4"));
}

#[test]
fn chosen_stores_survive_a_restart_and_an_unmounted_root_stays_listed() {
    let dir = tmp("persist");
    let (a, gone) = (tmp("pa"), tmp("pgone"));
    let prefs = dir.join("preferences.json");
    let mut s = Session { prefs_path: Some(prefs.clone()), ..Session::default() };
    s.execute("models.chooseStore", json!({"path": a})).unwrap();
    let ig = s.execute("models.chooseStore", json!({"path": gone})).unwrap()["index"].as_u64().unwrap();
    // The same root again does not add a second slot.
    assert_eq!(s.execute("models.chooseStore", json!({"path": a})).unwrap()["index"], json!(0));
    let mut s2 = Session { prefs_path: Some(prefs.clone()), ..Session::default() };
    s2.prefs = crate::autosave::Preferences::load(&prefs);
    let listed = s2.execute("models.stores", json!({})).unwrap();
    assert_eq!(listed["stores"].as_array().unwrap().len(), 2);
    // Unmount the second root: listed as unavailable, slot kept, moves refused, nothing deleted.
    fs::remove_dir_all(&gone).unwrap();
    let listed = s2.execute("models.stores", json!({})).unwrap();
    assert_eq!(listed["stores"][ig as usize]["available"], json!(false));
    assert_eq!(listed["stores"][0]["available"], json!(true));
    let h = "a".repeat(64);
    assert!(s2.execute("models.moveModel", json!({"hash": h, "from": 0, "to": ig})).is_err());
    assert_eq!(s2.execute("models.stores", json!({})).unwrap()["stores"].as_array().unwrap().len(), 2);
}

fn record(weights: &str, sha: &str) -> serde_json::Value {
    json!({
        "id": "test/model", "family": "test", "revision": "v1.0",
        "source": {"url": "https://example.org/m", "trust": "canonical", "status": "ok"},
        "license": {"weights": weights, "dataset": "MIT", "code": "MIT", "dependencies": "MIT"},
        "artifacts": [{"file_name": "model.onnx", "format": "onnx", "sha256": sha, "size_bytes": 10, "precision": null, "quantization": null}],
        "capabilities": ["audio.vad"], "state": "discovered", "vram_mib": null, "ram_mib": null
    })
}

#[test]
fn download_needs_a_chosen_store_and_accepted_terms_and_saves_the_acceptance() {
    let mut s = Session::default();
    let sha = "c".repeat(64);
    // No store chosen: refused, nothing downloaded.
    assert!(s.execute("models.download", json!({"record": record("MIT", &sha), "store": 0})).is_err());
    let a = tmp("dl");
    let i = s.execute("models.chooseStore", json!({"path": a})).unwrap()["index"].as_u64().unwrap();
    // The file is already in the store (one copy per hash): nothing to fetch.
    let dir = a.canonicalize().unwrap().join("cfa4-models").join(&sha[..2]);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(&sha), b"x").unwrap();
    let clear = s.execute("models.download", json!({"record": record("MIT", &sha), "store": i})).unwrap();
    assert_eq!(clear["downloaded"], json!(0));
    // Unclear weights terms: refused until the user accepts; the acceptance is saved once.
    let unclear = record("unknown", &sha);
    let err = s.execute("models.download", json!({"record": unclear, "store": i})).unwrap_err().to_string();
    assert!(err.contains("not accepted"), "{err}");
    assert!(s.prefs.model_acceptances.models().is_empty());
    // The flag is gone, and the acceptance is a human_only command (E5a).
    assert!(s.execute("models.download", json!({"record": unclear, "store": i, "acceptTerms": true})).unwrap_err().to_string().contains("acceptTerms"));
    assert!(s.prefs.model_acceptances.models().is_empty());
    assert!(matches!(s.execute("models.license.accept", json!({"record": unclear})), Err(crate::EngineError::HumanOnly(_))));
    assert!(s.prefs.model_acceptances.models().is_empty());
    assert_eq!(s.execute_human("models.license.accept", json!({"record": unclear})).unwrap()["accepted"], true);
    assert_eq!(s.prefs.model_acceptances.models().len(), 1);
    let ok = s.execute("models.download", json!({"record": unclear, "store": i})).unwrap();
    assert_eq!(ok["downloaded"], json!(0));
    // Accepted: no flag needed the next time.
    assert!(s.execute("models.download", json!({"record": unclear, "store": i})).is_ok());
}

#[test]
fn download_refuses_a_bad_record_without_panicking() {
    let mut s = Session::default();
    let a = tmp("dlbad");
    let i = s.execute("models.chooseStore", json!({"path": a})).unwrap()["index"].as_u64().unwrap();
    for p in [json!({"store": i}), json!({"record": 5, "store": i}), json!({"record": {}, "store": i}), json!({"record": record("MIT", "nothex"), "store": i})]
    {
        assert!(s.execute("models.download", p).is_err());
    }
}

#[test]
fn a_download_is_a_background_job_that_does_not_block_and_installs_nothing_on_failure() {
    let mut s = Session::default();
    let a = tmp("dljob");
    let i = s.execute("models.chooseStore", json!({"path": a})).unwrap()["index"].as_u64().unwrap();
    let sha = "d".repeat(64);
    let started = s.execute("models.download", json!({"record": record("MIT", &sha), "store": i})).unwrap();
    let job = started["job"].as_u64().expect("a job id, not a finished download");
    assert_eq!((started["poll"].as_str(), started["cancel"].as_str()), (Some("jobs.list"), Some("jobs.cancel")), "{started}");
    let listed = s.execute("jobs.list", json!({})).unwrap();
    let mine = listed.as_array().unwrap().iter().find(|j| j["id"] == job).expect("the job is listed").clone();
    assert_eq!(mine["label"], json!("Download model test/model"));
    // The test machine has no reachable file source: the job ends with an error, not a panic.
    let mut done = None;
    for _ in 0..600 {
        s.poll_persistence();
        let now = s.execute("jobs.list", json!({})).unwrap();
        let j = now.as_array().unwrap().iter().find(|j| j["id"] == job).unwrap().clone();
        if j["finished"] == json!(true) {
            done = Some(j);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let done = done.expect("the job finishes");
    assert!(done["result"]["error"].is_string(), "{done}");
    // Nothing was installed: the store holds no file of that hash.
    let installed = a.canonicalize().unwrap().join("cfa4-models").join(&sha[..2]).join(&sha);
    assert!(!installed.exists());
    // `wait: true` keeps the blocking behaviour and reports the same failure as the call's error.
    assert!(s.execute("models.download", json!({"record": record("MIT", &sha), "store": i, "wait": true})).is_err());
}

#[test]
fn the_licence_commands_read_for_anyone_and_decide_only_for_a_human() {
    let mut s = Session::default();
    let sha = "d".repeat(64);
    let unclear = record("unknown", &sha);
    let st = s.execute("models.license.status", json!({"record": unclear})).unwrap();
    assert_eq!(st["needsAcceptance"], true);
    assert_eq!(st["accepted"], false);
    assert!(!st["warnings"].as_array().unwrap().is_empty());
    assert_eq!(st["weightSha256"], json!(sha));
    // CLI, MCP and control channel (`execute`) refuse the decisions, and nothing is recorded
    for id in ["models.license.accept", "models.license.revoke"] {
        assert!(matches!(s.execute(id, json!({"record": unclear})), Err(crate::EngineError::HumanOnly(_))), "{id}");
    }
    assert!(s.prefs.model_acceptances.models().is_empty());
    // a clear licence has nothing to accept; a bad record is an error, not a panic
    assert!(s.execute_human("models.license.accept", json!({"record": record("MIT", &sha)})).is_err());
    for bad in [json!({}), json!({"record": 5}), json!({"record": record("unknown", "nothex")})] {
        assert!(s.execute_human("models.license.accept", bad).is_err());
    }
    // accept for everywhere and for one project; the status lists both
    s.execute_human("models.license.accept", json!({"record": unclear})).unwrap();
    s.execute_human("models.license.accept", json!({"record": unclear, "project": "/p/a.fcproj"})).unwrap();
    let st = s.execute("models.license.status", json!({"record": unclear, "project": "/p/a.fcproj"})).unwrap();
    assert_eq!((st["needsAcceptance"].clone(), st["accepted"].clone()), (json!(false), json!(true)));
    assert_eq!(st["acceptances"].as_array().unwrap().len(), 2);
    // revoke the project one only
    let r = s.execute_human("models.license.revoke", json!({"record": unclear, "project": "/p/a.fcproj"})).unwrap();
    assert_eq!(r["revoked"], true);
    assert_eq!(s.execute_human("models.license.revoke", json!({"record": unclear, "project": "/p/a.fcproj"})).unwrap()["revoked"], false);
    assert_eq!(s.execute("models.license.status", json!({"record": unclear})).unwrap()["acceptances"].as_array().unwrap().len(), 1);
}

#[test]
fn resources_are_read_only_measured_apart_from_derived_and_fit_can_use_them() {
    let mut s = Session::default();
    let a = tmp("res");
    let i = s.execute("models.chooseStore", json!({"path": a})).unwrap()["index"].as_u64().unwrap();
    let before = s.prefs.model_stores.clone();
    let r = s.execute("models.resources", json!({})).unwrap();
    assert_eq!(s.prefs.model_stores, before, "reading changes nothing");
    assert!(r["measured"]["devices"].is_array() && r["derived"]["fit"].is_object() && r["errors"].is_array());
    let store = &r["measured"]["stores"][usize::try_from(i).unwrap()];
    assert_eq!(store["available"], true);
    assert!(store["freeBytes"].is_u64());
    // without `detect` the old rule stands: the caller must give RAM and cores
    assert!(s.execute("models.fit", json!({"model": "x"})).is_err());
    // with `detect` a given value wins, and an unknown model still answers
    let f = s.execute("models.fit", json!({"model": "no-such-model-zzzz-9999", "detect": true, "ramGb": 16, "cpuCores": 8})).unwrap();
    assert_eq!(f["verdict"], json!("Unknown"));
    // a hostile value is an error even with `detect`
    assert!(s.execute("models.fit", json!({"model": "x", "detect": true, "ramGb": -1})).is_err());
}

#[test]
fn a_refused_download_waits_for_the_user_until_accepted_and_the_list_is_bounded() {
    let mut s = Session::default();
    let a = tmp("pending");
    let i = s.execute("models.chooseStore", json!({"path": a})).unwrap()["index"].as_u64().unwrap();
    let sha = "e".repeat(64);
    let unclear = record("unknown", &sha);
    let pending = |s: &mut Session| s.execute("models.license.pending", json!({})).unwrap()["entries"].as_array().unwrap().clone();
    // A bad record is refused before the licence question and is not listed.
    assert!(s.execute("models.download", json!({"record": record("unknown", "nothex"), "store": i})).is_err());
    assert!(pending(&mut s).is_empty());
    for _ in 0..2 {
        assert!(s.execute("models.download", json!({"record": unclear, "store": i})).is_err());
    }
    let list = pending(&mut s);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["record"]["id"], "test/model");
    assert_eq!(list[0]["weightSha256"], json!(sha));
    assert_eq!(list[0]["project"], json!(null));
    assert!(!list[0]["warnings"].as_array().unwrap().is_empty());
    assert!(matches!(s.execute("models.license.accept", json!({"record": list[0]["record"]})), Err(crate::EngineError::HumanOnly(_))));
    s.execute_human("models.license.accept", json!({"record": list[0]["record"]})).unwrap();
    assert!(pending(&mut s).is_empty());
    // The 101st refusal drops the oldest one.
    for n in 0..101 {
        assert!(s.execute("models.download", json!({"record": record("unknown", &format!("{n:064x}")), "store": i})).is_err());
    }
    let list = pending(&mut s);
    assert_eq!(list.len(), 100);
    assert_eq!(list[0]["weightSha256"], json!(format!("{:064x}", 1)));
}

/// A small GGUF: one `llama` tensor of 64 F32 elements, plus the chat template given.
fn gguf_bytes(template: &str) -> Vec<u8> {
    fn text(out: &mut Vec<u8>, s: &str) {
        out.extend((s.len() as u64).to_le_bytes());
        out.extend(s.as_bytes());
    }
    let mut v = b"GGUF".to_vec();
    v.extend(3u32.to_le_bytes());
    v.extend(1u64.to_le_bytes());
    v.extend(2u64.to_le_bytes());
    for (key, value) in [("general.architecture", "llama"), ("tokenizer.chat_template", template)] {
        text(&mut v, key);
        v.extend(8u32.to_le_bytes());
        text(&mut v, value);
    }
    text(&mut v, "weights");
    v.extend(1u32.to_le_bytes());
    v.extend(64u64.to_le_bytes());
    v.extend([0u8; 12]);
    v.resize(v.len().next_multiple_of(32) + 256, 0);
    v
}

#[test]
fn a_local_gguf_gets_a_report_and_a_refused_file_no_fit_verdict() {
    let dir = tmp("gguf-fit");
    let file = dir.join("Tiny-Q4.gguf");
    let mut s = Session::default();
    let mut fit = |bytes: &[u8]| {
        std::fs::write(&file, bytes).unwrap();
        s.execute("models.fit", json!({"file": file, "ramGb": 16, "cpuCores": 8})).unwrap()
    };

    let r = fit(&gguf_bytes("{{ messages }}"));
    assert_eq!((&r["gguf"]["state"], &r["gguf"]["load"], &r["gguf"]["architecture"]), (&json!("UNVERIFIED"), &json!("allowed"), &json!("llama")));
    assert_eq!(r["verdict"]["Fit"]["mode"], json!("CpuOnly"), "{r}");

    let r = fit(&gguf_bytes("{{ x.__globals__ }}"));
    assert_eq!((&r["verdict"], &r["gguf"]["load"]), (&json!("Unknown"), &json!("refused")));

    let r = fit(b"GGUF");
    assert_eq!((&r["verdict"], &r["gguf"]["load"]), (&json!("Unknown"), &json!("refused")));

    let r = s.execute("models.fit", json!({"file": dir, "ramGb": 16, "cpuCores": 8})).unwrap();
    assert_eq!(r["gguf"]["load"], json!("refused"));
}

#[test]
fn the_shared_folder_becomes_the_store_only_when_none_is_chosen() {
    let (shared, other) = (tmp("shared"), tmp("other"));
    let mut s = Session { prefs_path: Some(tmp("shared-prefs").join("preferences.json")), ..Session::default() };
    crate::models::record_shared_store(&mut s, None).unwrap();
    crate::models::record_shared_store(&mut s, Some(shared.join("missing"))).unwrap();
    assert!(s.prefs.model_stores.is_empty());
    crate::models::record_shared_store(&mut s, Some(shared)).unwrap();
    assert_eq!(s.prefs.model_stores.len(), 1);
    let first = s.prefs.model_stores.clone();
    crate::models::record_shared_store(&mut s, Some(other)).unwrap();
    assert_eq!(s.prefs.model_stores, first);
}
