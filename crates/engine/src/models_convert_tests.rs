use std::os::unix::fs::PermissionsExt;

use cfa4_ai_models::sha256_reader;

use super::*;

struct Fixed(ScanOutcome);

impl Scanner for Fixed {
    fn scan(&self, _: &Path) -> ScanOutcome {
        self.0.clone()
    }
}

fn tmp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("cfa4-convert-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p.canonicalize().unwrap()
}

fn safetensors() -> Vec<u8> {
    let json = br#"{"w":{"dtype":"F32","shape":[1],"data_offsets":[0,4]}}"#;
    let mut v = (json.len() as u64).to_le_bytes().to_vec();
    v.extend_from_slice(json);
    v.extend_from_slice(&[0, 0, 0, 0]);
    v
}

/// A stand-in launcher that writes a safetensors file and reports it.
fn fake(dir: &Path) -> Converter {
    let made = dir.join("made");
    fs::write(&made, safetensors()).unwrap();
    let hash = sha256_reader(&[0u8; 4][..]).unwrap().0;
    let report =
        format!(r#"{{"ok":true,"torch":"2.14","tensors":[{{"name":"w","dtype":"F32","shape":[1],"sha256":"{}"}}],"shared":[],"dropped":[]}}"#, hash.as_str());
    let launcher = dir.join("launch");
    fs::write(&launcher, format!("#!/bin/sh\nfor a; do last=\"$a\"; done\ncp '{}' \"$last\"\necho '{report}'\n", made.display())).unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    Converter { launcher, python: PathBuf::from("/venv/bin/python"), timeout: Duration::from_secs(20) }
}

fn setup(tag: &str) -> (Session, PathBuf, StoreLocation) {
    let dir = tmp(tag);
    fs::create_dir_all(dir.join("store")).unwrap();
    let source = dir.join("model.pt");
    fs::write(&source, b"\x80\x02pickle").unwrap();
    let mut s = Session::default();
    s.execute("models.chooseStore", json!({"path": dir.join("store")})).unwrap();
    let store = open_store(&s, 0, C).unwrap();
    (s, source, store)
}

#[test]
fn a_scanner_finding_stops_before_the_converter() {
    let (_, source, store) = setup("scan");
    let converter = fake(source.parent().unwrap());
    let bad = Fixed(ScanOutcome::Unsupported);
    assert!(convert_file(&source, &store, &bad, &converter).is_err());
    assert_eq!(fs::read_dir(store.staging_dir()).unwrap().count(), 0);
}

#[test]
fn only_the_users_approval_installs_the_converted_file() {
    let (mut s, source, store) = setup("approve");
    let converter = fake(source.parent().unwrap());
    let done = convert_file(&source, &store, &Fixed(ScanOutcome::Clean), &converter).unwrap();
    let id = done["conversion"].as_str().unwrap().to_owned();
    let params = json!({"conversion": id, "store": 0, "id": "test/converted", "revision": "v1", "family": "test", "sourceUrl": "https://example.org/m",
        "capability": "audio.vad", "licenseWeights": "MIT", "licenseDataset": "MIT", "licenseCode": "MIT", "licenseDependencies": "MIT"});
    assert!(s.execute("models.convert.approve", params.clone()).is_err(), "an agent or the CLI cannot approve");
    let installed = s.execute_human("models.convert.approve", params.clone()).unwrap();
    assert_eq!(installed["results"][0]["status"], "installed", "{installed}");
    let hash = cfa4_ai_models::Sha256Hex::parse(done["sha256"].as_str().unwrap()).unwrap();
    assert!(store.store_path(&hash).is_file());
    assert_eq!(fs::read(&source).unwrap(), b"\x80\x02pickle", "the original stays");
    assert!(s.execute_human("models.convert.approve", params).is_err(), "used up");
}

#[test]
fn a_discarded_or_foreign_id_is_nothing() {
    let (mut s, source, store) = setup("discard");
    let converter = fake(source.parent().unwrap());
    let done = convert_file(&source, &store, &Fixed(ScanOutcome::Clean), &converter).unwrap();
    for bad in ["..", "convert-/../x", "convert-none"] {
        assert!(s.execute("models.convert.discard", json!({"conversion": bad, "store": 0})).is_err(), "{bad}");
    }
    s.execute("models.convert.discard", json!({"conversion": done["conversion"], "store": 0})).unwrap();
    assert_eq!(fs::read_dir(store.staging_dir()).unwrap().count(), 0);
}
