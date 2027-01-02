//! `models.import` (plan 1.12, 6m.2): the acceptance points of the step.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use cfa4_ai_models::{ModelRecord, sha256_reader};
use serde_json::{Value, json};

use crate::Session;
use crate::models::{InstalledFile, InstalledModel, ModelCheck, ModelJournal, SavedAcceptance};

#[derive(Default)]
struct Journal {
    imported: Mutex<Vec<(String, String)>>,
    checks: Mutex<Vec<ModelCheck>>,
}

impl ModelJournal for Journal {
    fn store_chosen(&self, _: &str) {}
    fn accepted(&self, _: &SavedAcceptance) {}
    fn imported(&self, record: &ModelRecord, _: &str) {
        self.imported.lock().unwrap().push((record.id.as_str().to_owned(), record.state.name().to_owned()));
    }
    fn moved(&self, _: &str, _: &str, _: &str) {}
    fn list(&self) -> Result<Vec<InstalledModel>, String> {
        Ok(Vec::new())
    }
    fn verified(&self, _: &str, checks: &[ModelCheck]) {
        self.checks.lock().unwrap().extend_from_slice(checks);
    }
}

fn tmp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("cfa4-models-import-{}-{tag}", std::process::id()));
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

fn setup(tag: &str, name: &str, data: &[u8]) -> (Session, PathBuf, PathBuf) {
    let dir = tmp(tag);
    let file = dir.join(name);
    fs::write(&file, data).unwrap();
    let store = dir.join("store");
    fs::create_dir_all(&store).unwrap();
    let mut s = Session::default();
    s.execute("models.chooseStore", json!({"path": store})).unwrap();
    (s, file, store)
}

fn params(file: &Path, licence: &str) -> Value {
    json!({"path": file, "store": 0, "id": "test/local", "revision": "v1", "family": "test", "sourceUrl": "https://example.org/m",
           "capability": "audio.vad", "licenseWeights": licence, "licenseDataset": licence, "licenseCode": "MIT", "licenseDependencies": "MIT", "wait": true})
}

/// The files of the three areas of a store.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { out.extend(files(&p)) } else { out.push(p) }
    }
    out
}

#[test]
fn a_good_file_is_installed_and_recorded_and_the_original_stays() {
    let data = safetensors();
    let hash = sha256_reader(&data[..]).unwrap().0;
    let (mut s, file, store) = setup("good", "m.safetensors", &data);
    let journal = Arc::new(Journal::default());
    s.model_journal = Some(journal.clone());
    let mut p = params(&file, "MIT");
    p["expectedSha256"] = json!(hash.as_str().to_uppercase());
    let r = s.execute("models.import", p).unwrap();
    assert_eq!(r["results"][0]["status"], "installed", "{r}");
    assert_eq!(files(&store).iter().map(|f| f.file_name().unwrap().to_str().unwrap()).collect::<Vec<_>>(), [hash.as_str()]);
    assert_eq!(fs::read(&file).unwrap(), data);
    assert_eq!(*journal.imported.lock().unwrap(), [("test/local".to_owned(), "installed".to_owned())]);
    let checks = journal.checks.lock().unwrap();
    assert_eq!(checks.iter().map(|c| (c.kind, c.result)).collect::<Vec<_>>(), [("hash", "pass"), ("format", "pass"), ("license", "pass")]);
    // the inspector's verdict is kept with the format check, and only there
    assert_eq!(checks.iter().map(|c| c.verdict.as_deref()).collect::<Vec<_>>(), [None, Some("clean"), None]);
}

#[test]
fn a_missing_field_or_a_wrong_hash_writes_nothing() {
    let (mut s, file, store) = setup("bad", "m.safetensors", &safetensors());
    for key in ["path", "store", "id", "revision", "family", "sourceUrl", "capability"] {
        let mut p = params(&file, "MIT");
        p.as_object_mut().unwrap().remove(key);
        assert!(s.execute("models.import", p).is_err(), "{key}");
    }
    for (key, value) in
        [("sourceUrl", json!("http://example.org/m")), ("revision", json!("latest")), ("path", json!("relative")), ("expectedSha256", json!("a".repeat(64)))]
    {
        let mut p = params(&file, "MIT");
        p[key] = value;
        assert!(s.execute("models.import", p).is_err(), "{key}");
    }
    assert!(files(&store).is_empty(), "{:?}", files(&store));
}

#[test]
fn a_fake_format_a_pickle_without_modelscan_and_a_broken_gguf_are_not_installed() {
    for (tag, name, data, status) in [
        ("fake", "m.safetensors", b"just text, no model".to_vec(), "refused"),
        ("pickle", "m.pkl", [&[0x80_u8, 0x04][..], b"generated harmless stream"].concat(), "refused"),
        ("gguf", "m.gguf", b"GGUF\x03\0\0\0".to_vec(), "quarantined"),
    ] {
        if tag == "pickle" && std::env::var_os("CFA4_MODELSCAN").is_some() {
            continue;
        }
        let (mut s, file, store) = setup(tag, name, &data);
        let journal = Arc::new(Journal::default());
        s.model_journal = Some(journal.clone());
        let r = s.execute("models.import", params(&file, "MIT")).unwrap();
        assert_eq!(r["results"][0]["status"], status, "{tag}: {r}");
        assert!(files(&store).iter().all(|f| !f.starts_with(store.join("cfa4-models"))), "{tag}");
        assert_eq!(files(&store).len(), usize::from(status == "quarantined"), "{tag}: {:?}", files(&store));
        // a quarantined file keeps why: a cut-off GGUF header is `incomplete`
        let stored = journal.checks.lock().unwrap().iter().find_map(|c| c.verdict.clone());
        assert_eq!(stored.as_deref(), (status == "quarantined").then_some("incomplete"), "{tag}");
    }
}

#[test]
fn an_unclear_licence_waits_for_the_user_and_then_imports() {
    let (mut s, file, store) = setup("licence", "m.safetensors", &safetensors());
    let err = s.execute("models.import", params(&file, "unknown")).unwrap_err().to_string();
    assert!(err.contains("test/local"), "{err}");
    assert!(files(&store).is_empty());
    let entries = s.execute("models.license.pending", json!({})).unwrap()["entries"].clone();
    assert_eq!(entries.as_array().unwrap().len(), 1);
    s.execute_human("models.license.accept", json!({"record": entries[0]["record"]})).unwrap();
    let r = s.execute("models.import", params(&file, "unknown")).unwrap();
    assert_eq!(r["results"][0]["status"], "installed", "{r}");
}

#[test]
fn the_background_job_installs_and_can_be_listed() {
    let (mut s, file, store) = setup("job", "m.safetensors", &safetensors());
    let mut p = params(&file, "MIT");
    p["wait"] = json!(false);
    let job = s.execute("models.import", p).unwrap()["job"].clone();
    let start = web_time::Instant::now();
    loop {
        let jobs = s.execute("jobs.list", json!({})).unwrap();
        let j = jobs.as_array().unwrap().iter().find(|j| j["id"] == job).unwrap().clone();
        if j["finished"] == json!(true) {
            assert!(j["result"]["error"].is_null(), "{j}");
            break;
        }
        assert!(start.elapsed().as_secs() < 60, "the import did not finish: {j}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(files(&store).len(), 1);
}

#[test]
fn a_sharded_model_folder_is_installed_whole_with_its_package_hash() {
    let dir = tmp("folder");
    let model = dir.join("model");
    fs::create_dir_all(&model).unwrap();
    fs::write(model.join("model.safetensors"), safetensors()).unwrap();
    fs::write(model.join("config.json"), b"{}").unwrap();
    fs::write(model.join("modeling.py"), b"print(1)").unwrap();
    let store = dir.join("store");
    fs::create_dir_all(&store).unwrap();
    let mut s = Session::default();
    s.execute("models.chooseStore", json!({"path": store})).unwrap();
    let journal = Arc::new(Journal::default());
    s.model_journal = Some(journal.clone());

    let seen = s.execute("models.package.preview", json!({"path": model})).unwrap();
    assert_eq!(seen["files"].as_array().map(Vec::len), Some(2));
    assert_eq!(seen["skipped"][0]["reason"], "code");

    let r = s.execute("models.import", params(&model, "MIT")).unwrap();
    assert_eq!(r["results"][0]["status"], "installed", "{r}");
    assert_eq!(r["package"].as_str().map(str::len), Some(64));
    assert_eq!(*journal.imported.lock().unwrap(), [("test/local".to_owned(), "installed".to_owned())]);
    // two store files, the package descriptor and the view's two links
    assert_eq!(files(&store).len(), 5);
    assert!(model.join("config.json").is_file());
}

#[test]
fn a_folder_with_a_broken_weight_file_installs_nothing() {
    let dir = tmp("folder-bad");
    let model = dir.join("model");
    fs::create_dir_all(&model).unwrap();
    fs::write(model.join("model-1.safetensors"), safetensors()).unwrap();
    fs::write(model.join("model-2.safetensors"), b"broken").unwrap();
    let store = dir.join("store");
    fs::create_dir_all(&store).unwrap();
    let mut s = Session::default();
    s.execute("models.chooseStore", json!({"path": store})).unwrap();
    let r = s.execute("models.import", params(&model, "MIT")).unwrap();
    assert_eq!(r["results"][0]["status"], "quarantined", "{r}");
    assert!(files(&store).iter().all(|p| p.components().any(|c| c.as_os_str() == ".quarantine")));
}

/// A journal that lists what was imported, for the commands that ask what else uses a file.
#[derive(Default)]
struct Listed(Mutex<Vec<InstalledModel>>);

impl ModelJournal for Listed {
    fn store_chosen(&self, _: &str) {}
    fn accepted(&self, _: &SavedAcceptance) {}
    fn imported(&self, record: &ModelRecord, root: &str) {
        let files = record
            .artifacts
            .iter()
            .map(|a| InstalledFile { sha256: a.sha256.as_str().into(), file_name: a.file_name.clone(), size_bytes: a.size_bytes, stores: vec![root.into()] })
            .collect();
        let model = InstalledModel {
            id: record.id.as_str().into(),
            family: record.family.clone(),
            revision: record.revision.as_str().into(),
            state: record.state.name().into(),
            files,
        };
        self.0.lock().unwrap().push(model);
    }
    fn moved(&self, _: &str, _: &str, _: &str) {}
    fn removed(&self, key: &str, _: &[String], _: &str) {
        self.0.lock().unwrap().retain(|m| m.id != key);
    }
    fn list(&self) -> Result<Vec<InstalledModel>, String> {
        Ok(self.0.lock().unwrap().clone())
    }
}

#[test]
fn a_model_folder_is_handed_over_and_deleted_without_touching_shared_files() {
    let dir = tmp("remove");
    let store = dir.join("store");
    fs::create_dir_all(&store).unwrap();
    let mut s = Session { model_journal: Some(Arc::new(Listed::default())), ..Default::default() };
    s.execute("models.chooseStore", json!({"path": store})).unwrap();
    for (id, config) in [("test/one", "{\"a\":1}"), ("test/two", "{\"a\":2}")] {
        let folder = dir.join(config.len().to_string() + &id[5..]);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("model.safetensors"), safetensors()).unwrap();
        fs::write(folder.join("config.json"), config).unwrap();
        let mut p = params(&folder, "MIT");
        p["id"] = json!(id);
        let done = s.execute("models.import", p).unwrap();
        assert_eq!(done["results"][0]["status"], "installed", "{done}");
    }
    let installed = |files: &[PathBuf]| files.iter().filter(|p| p.components().any(|c| c.as_os_str() == ".packages")).count();
    assert_eq!(installed(&files(&store)), 2);
    let digest = files(&store)
        .into_iter()
        .find(|p| p.parent().is_some_and(|d| d.ends_with(".packages")))
        .and_then(|p| p.file_stem().and_then(|n| n.to_str()).map(str::to_owned))
        .unwrap();
    let view = s.execute("models.package.view", json!({"package": digest, "store": 0})).unwrap();
    assert!(Path::new(view["path"].as_str().unwrap()).join("model.safetensors").is_file());

    // a runner check asks by the package hash
    let roots = [store.to_string_lossy().into_owned()];
    let facts = crate::models_route::package_facts(&roots, &digest).unwrap();
    assert!(facts.present && facts.format == "safetensors", "{facts:?}");

    assert!(s.execute("models.remove", json!({"key": "test/one"})).is_err(), "only a person deletes a model");
    let done = s.execute_human("models.remove", json!({"key": "test/one"})).unwrap();
    // the weights are shared with the other model
    assert_eq!(done["deletedFiles"], 1);
    assert_eq!(installed(&files(&store)), 1);
    assert!(s.execute_human("models.remove", json!({"key": "test/one"})).is_err());
}
