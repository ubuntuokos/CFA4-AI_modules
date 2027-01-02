use serde_json::json;

use super::*;

/// A fresh scratch folder under the system temp directory.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cfa4-models-root-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn session(root: &Path) -> Session {
    Session { models_root: Some(root.to_path_buf()), ..Default::default() }
}

#[test]
fn the_root_is_the_only_store_and_preferences_stay() {
    let root = scratch("store");
    let mut s = session(&root);
    s.prefs.model_stores = vec!["/somewhere/else".into()];
    let expected = root.canonicalize().unwrap().to_string_lossy().into_owned();
    let listed = s.execute("models.stores", json!({})).unwrap();
    assert_eq!(listed["stores"].as_array().unwrap().len(), 1);
    assert_eq!(listed["stores"][0]["root"], expected.as_str());
    assert_eq!(s.execute("models.chooseStore", json!({"path": expected})).unwrap()["index"], 0);
    let other = scratch("other");
    assert!(s.execute("models.chooseStore", json!({"path": &other})).is_err());
    assert_eq!(s.prefs.model_stores, ["/somewhere/else"]);
    assert_eq!(std::fs::read_dir(&other).unwrap().count(), 0);
}

#[test]
fn speech_models_go_under_the_root() {
    let root = scratch("speech");
    assert_eq!(speech_download_dir(Some(&root)).unwrap(), root.join("speech"));
    // the probe file is gone again
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
}

#[test]
fn an_unusable_root_is_an_error_not_a_fallback() {
    let dir = scratch("bad");
    let file = dir.join("file");
    std::fs::write(&file, b"x").unwrap();
    let missing = dir.join("missing");
    for bad in [Path::new("relative/models"), missing.as_path(), file.as_path()] {
        assert!(speech_download_dir(Some(bad)).is_err(), "{}", bad.display());
    }
    assert!(!missing.exists(), "the root is never created");
    let mut s = session(&missing);
    assert!(s.execute("models.chooseStore", json!({"path": missing})).is_err());
}
