use std::path::Path;
use std::sync::{Arc, Mutex};

use cfa4_ai_models::{ManifestFile, ModelManifest};
use serde_json::json;

use super::*;

#[derive(Default)]
struct Journal {
    models: Vec<InstalledModel>,
    links: Mutex<Vec<(String, ModelLink)>>,
}

impl ModelJournal for Journal {
    fn store_chosen(&self, _: &str) {}
    fn accepted(&self, _: &crate::models::SavedAcceptance) {}
    fn imported(&self, _: &cfa4_ai_models::ModelRecord, _: &str) {}
    fn moved(&self, _: &str, _: &str, _: &str) {}
    fn list(&self) -> std::result::Result<Vec<InstalledModel>, String> {
        Ok(self.models.clone())
    }
    fn attach(&self, key: &str, link: &ModelLink) -> std::result::Result<(), String> {
        let mut links = self.links.lock().map_err(|e| e.to_string())?;
        links.retain(|(k, l)| !(k == key && l.parent_key == link.parent_key && l.relation == link.relation));
        links.push((key.to_owned(), link.clone()));
        Ok(())
    }
    fn lineage(&self, key: &str) -> std::result::Result<Vec<ModelLink>, String> {
        Ok(self.links.lock().map_err(|e| e.to_string())?.iter().filter(|(k, _)| k == key).map(|(_, l)| l.clone()).collect())
    }
    fn adapters_of(&self, key: &str) -> std::result::Result<Vec<String>, String> {
        Ok(self.links.lock().map_err(|e| e.to_string())?.iter().filter(|(_, l)| l.parent_key == key).map(|(k, _)| k.clone()).collect())
    }
}

/// A safetensors file of zeros with these F32 tensors.
fn safetensors(tensors: &[(&str, &[u64])]) -> Vec<u8> {
    let mut header = serde_json::Map::new();
    let mut at = 0u64;
    for (name, shape) in tensors {
        let bytes = shape.iter().product::<u64>() * 4;
        header.insert((*name).to_owned(), json!({"dtype": "F32", "shape": shape, "data_offsets": [at, at + bytes]}));
        at += bytes;
    }
    let json = serde_json::to_vec(&header).unwrap();
    let mut out = (json.len() as u64).to_le_bytes().to_vec();
    out.extend_from_slice(&json);
    out.resize(out.len() + usize::try_from(at).unwrap(), 0);
    out
}

/// Puts a model's files into the store and gives its database record.
fn model(store: &StoreLocation, root: &str, key: &str, files: &[(&str, Vec<u8>)]) -> InstalledModel {
    let files: Vec<InstalledFile> = files
        .iter()
        .map(|(name, bytes)| {
            let (hash, size) = cfa4_ai_models::sha256_reader(bytes.as_slice()).unwrap();
            let path = store.store_path(&hash);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
            InstalledFile { sha256: hash.as_str().to_owned(), file_name: (*name).to_owned(), size_bytes: size, stores: vec![root.to_owned()] }
        })
        .collect();
    if files.len() > 1 {
        describe(store, &files);
    }
    InstalledModel { id: key.to_owned(), family: "f".into(), revision: "v1".into(), state: "installed".into(), files }
}

/// The descriptor an installed model folder has in its store.
fn describe(store: &StoreLocation, files: &[InstalledFile]) {
    let files = files
        .iter()
        .map(|f| {
            let cfa4_ai_models::Disposition::Include(kind, role) = cfa4_ai_models::support::classify(&f.file_name) else { panic!("not a model file") };
            ManifestFile { file_name: f.file_name.clone(), kind, role: Some(role), sha256: Sha256Hex::parse(&f.sha256).unwrap(), size_bytes: f.size_bytes }
        })
        .collect();
    let manifest = ModelManifest::new(files).unwrap();
    let folder = store.store_dir().join(".packages");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(format!("{}.json", manifest.digest().unwrap().as_str())), serde_json::to_string(&manifest).unwrap()).unwrap();
}

fn session(dir: &Path) -> (Session, Vec<InstalledModel>) {
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all(dir).unwrap();
    let mut s = Session::default();
    s.execute("models.chooseStore", json!({"path": dir.canonicalize().unwrap()})).unwrap();
    let store = open_store(&s, 0, "test").unwrap();
    let root = s.prefs.model_stores[0].clone();
    let lora = safetensors(&[("base_model.model.model.q.lora_A.weight", &[2, 4]), ("base_model.model.model.q.lora_B.weight", &[8, 2])]);
    let config = br#"{"peft_type":"LORA","base_model_name_or_path":"org/base"}"#.to_vec();
    let models = vec![
        model(&store, &root, "test/base", &[("model.safetensors", safetensors(&[("model.q.weight", &[8, 4])]))]),
        model(&store, &root, "test/other", &[("model.safetensors", safetensors(&[("model.q.weight", &[8, 6])]))]),
        model(&store, &root, "test/lora", &[("adapter_config.json", config), ("adapter_model.safetensors", lora)]),
    ];
    (s, models)
}

#[test]
fn an_adapter_is_attached_only_to_a_base_it_fits_and_opens_only_for_that_base() {
    let dir = std::env::temp_dir().join(format!("cfa4-adapter-{}", std::process::id()));
    let (mut s, models) = session(&dir);
    let journal = Arc::new(Journal { models, links: Mutex::default() });
    s.model_journal = Some(journal.clone());

    let view = |s: &mut Session, base: &str| s.execute("models.adapter.view", json!({"key": "test/lora", "base": base, "store": 0}));
    assert!(view(&mut s, "test/base").is_err(), "not recorded yet");
    assert!(s.execute("models.adapter.attach", json!({"key": "test/lora", "base": "test/base"})).is_err(), "only the user attaches");
    assert!(s.execute_human("models.adapter.attach", json!({"key": "test/lora", "base": "test/other"})).is_err(), "wrong size");
    assert!(s.execute_human("models.adapter.attach", json!({"key": "test/base", "base": "test/other"})).is_err(), "not an adapter");
    let done = s.execute_human("models.adapter.attach", json!({"key": "test/lora", "base": "test/base"})).unwrap();
    assert_eq!(done["layers"], 1);
    assert_eq!(view(&mut s, "test/base").unwrap()["match"], "structure");
    let seen = s.execute("models.lineage", json!({"key": "test/base"})).unwrap();
    assert_eq!(seen["adapters"], json!(["test/lora"]));
    let from = s.execute("models.lineage", json!({"key": "test/lora"})).unwrap();
    assert_eq!(from["madeFrom"][0]["parentKey"], "test/base");

    // the recorded package is not the one installed now
    journal.links.lock().unwrap()[0].1.parent_package = Some("0".repeat(64));
    assert!(view(&mut s, "test/base").unwrap_err().to_string().contains("changed"));
    // a base written down by training cannot be replaced by a header match
    journal.links.lock().unwrap()[0].1.params = json!({"basis": "recorded"});
    let err = s.execute_human("models.adapter.attach", json!({"key": "test/lora", "base": "test/base"})).unwrap_err();
    assert!(err.to_string().contains("another base model"), "{err}");
    let _ = fs::remove_dir_all(dir);
}
