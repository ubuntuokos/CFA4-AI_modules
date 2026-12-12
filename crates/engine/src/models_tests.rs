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
