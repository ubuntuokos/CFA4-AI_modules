use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::package::{PackageOutcome, check, finish, preview, stage};
use crate::record::ModelId;

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let p = std::env::temp_dir().join(format!("cfa4-view-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn weights(tensor: &str) -> Vec<u8> {
    let json = format!(r#"{{"{tensor}":{{"dtype":"F32","shape":[1],"data_offsets":[0,4]}}}}"#);
    let mut v = (json.len() as u64).to_le_bytes().to_vec();
    v.extend_from_slice(json.as_bytes());
    v.extend_from_slice(&[0, 0, 0, 0]);
    v
}

fn store() -> StoreLocation {
    StoreLocation::choose(&tmp("store"), 0).unwrap()
}

/// Installs a folder with one weight file named after `tensor` and a shared `config.json`.
fn install(store: &StoreLocation, tensor: &str) -> Sha256Hex {
    let root = tmp("src");
    fs::write(root.join("model.safetensors"), weights(tensor)).unwrap();
    fs::create_dir_all(root.join("tokenizer")).unwrap();
    fs::write(root.join("tokenizer/vocab.json"), b"{\"a\":0}").unwrap();
    let staged = stage(&root, &preview(&root).unwrap(), store, tensor, &mut |_| true).unwrap();
    let report = check(staged.dir(), staged.manifest()).unwrap();
    let id = ModelId::new("test/view").unwrap();
    assert!(matches!(finish(store, &staged, &report, &id, &[]).unwrap(), PackageOutcome::Installed));
    staged.manifest().digest().unwrap()
}

fn files(store: &StoreLocation, digest: &Sha256Hex) -> Vec<(String, Sha256Hex)> {
    read_package(store, digest).unwrap().files().iter().map(|f| (f.file_name.clone(), f.sha256.clone())).collect()
}

const NONE: &dyn Fn(&Sha256Hex) -> bool = &|_| false;

#[test]
fn the_view_has_the_original_names_and_is_not_a_second_copy() {
    let store = store();
    let digest = install(&store, "a");
    let view = open_for_runner(&store, &digest).unwrap();
    for (name, hash) in files(&store, &digest) {
        assert_eq!(fs::metadata(view.join(&name)).unwrap().ino(), fs::metadata(store.store_path(&hash)).unwrap().ino(), "{name}");
    }
    // a deleted or damaged view is built again
    fs::remove_dir_all(&view).unwrap();
    assert_eq!(open_for_runner(&store, &digest).unwrap(), view);
    fs::write(view.join("extra"), b"x").unwrap();
    open_for_runner(&store, &digest).unwrap();
    assert!(!view.join("extra").exists());
}

#[test]
fn a_shared_file_stays_until_nothing_uses_it() {
    let store = store();
    let (a, b) = (install(&store, "a"), install(&store, "b"));
    let shared = files(&store, &a).into_iter().find(|(n, _)| n == "tokenizer/vocab.json").unwrap().1;
    let gone = remove_package(&store, &a, NONE).unwrap();
    assert!(!gone.contains(&shared) && store.store_path(&shared).is_file());
    assert!(!view_path(&store, &a).exists() && open_for_runner(&store, &a).is_err());
    open_for_runner(&store, &b).unwrap();
    // another single-file model uses one of the files
    let kept = shared.clone();
    remove_package(&store, &b, &move |h| *h == kept).unwrap();
    assert!(store.store_path(&shared).is_file());
    assert!(remove_file(&store, &shared, NONE).unwrap());
}

#[test]
fn a_package_moves_together_and_keeps_what_others_use() {
    let (from, to) = (store(), store());
    let (a, b) = (install(&from, "a"), install(&from, "b"));
    let moved = move_package(&from, &to, &a, NONE).unwrap();
    assert_eq!((moved.moved.len(), moved.copied.len()), (1, 1));
    open_for_runner(&to, &a).unwrap();
    open_for_runner(&from, &b).unwrap();
    assert!(read_package(&from, &a).is_err());
}

#[test]
fn a_changed_store_file_or_a_quarantined_package_is_not_handed_over() {
    let store = store();
    let digest = install(&store, "a");
    assert!(open_for_runner(&store, &Sha256Hex::parse(&"0".repeat(64)).unwrap()).is_err());
    fs::create_dir_all(store.quarantine_dir().join(digest.as_str())).unwrap();
    assert!(open_for_runner(&store, &digest).is_err());
    fs::remove_dir_all(store.quarantine_dir().join(digest.as_str())).unwrap();
    let (name, hash) = files(&store, &digest).remove(0);
    let path = store.store_path(&hash);
    let len = fs::metadata(&path).unwrap().len() as usize;
    fs::remove_file(&path).unwrap();
    fs::write(&path, vec![1u8; len]).unwrap();
    let _ = fs::remove_dir_all(view_path(&store, &digest));
    assert!(open_for_runner(&store, &digest).is_err(), "{name}");
}
