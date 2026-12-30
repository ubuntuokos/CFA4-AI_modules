use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let p = std::env::temp_dir().join(format!("cfa4-pkg-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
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

const INDEX: &str = r#"{"weight_map":{"a":"model-1.safetensors","b":"model-2.safetensors"}}"#;

fn put(root: &Path, path: &str, data: &[u8]) {
    let to = root.join(path);
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::write(to, data).unwrap();
}

fn sharded() -> PathBuf {
    let root = tmp("src");
    put(&root, "model-1.safetensors", &weights("a"));
    put(&root, "model-2.safetensors", &weights("b"));
    put(&root, "model.safetensors.index.json", INDEX.as_bytes());
    put(&root, "tokenizer/vocab.json", b"{\"a\":0}");
    put(&root, "config.json", b"{}");
    root
}

fn store() -> StoreLocation {
    StoreLocation::choose(&tmp("store"), 0).unwrap()
}

fn id() -> ModelId {
    ModelId::new("test/package").unwrap()
}

fn staged_entries(store: &StoreLocation) -> usize {
    fs::read_dir(store.staging_dir()).unwrap().count()
}

#[test]
fn a_sharded_folder_installs_whole_and_the_source_stays() {
    let (root, store) = (sharded(), store());
    put(&root, "modeling.py", b"print(1)");
    put(&root, ".cache/x", b"x");
    let seen = preview(&root).unwrap();
    assert_eq!(seen.files.len(), 5);
    assert_eq!(seen.skipped.iter().map(|s| (s.path.as_str(), s.reason)).collect::<Vec<_>>(), [(".cache", LeftOut::Unknown), ("modeling.py", LeftOut::Code)]);
    let mut last = 0;
    let staged = stage(&root, &seen, &store, "p1", &mut |done| {
        last = done;
        true
    })
    .unwrap();
    assert_eq!(last, seen.total_bytes);
    let report = check(staged.dir(), staged.manifest()).unwrap();
    assert_eq!(report.verdict, Verdict::Clean, "{:?}", report.findings);
    assert_eq!(report.shard_numbers.get("model-2.safetensors"), Some(&1));
    assert!(report.inspections.contains_key("model-1.safetensors"));
    assert!(matches!(finish(&store, &staged, &report, &id(), &[]).unwrap(), PackageOutcome::Installed));
    assert!(staged.manifest().files().iter().all(|f| store.store_path(&f.sha256).is_file()));
    drop(staged);
    assert_eq!(staged_entries(&store), 0);
    assert_eq!(preview(&root).unwrap().files.len(), 5, "the source folder is only read");
}

#[test]
fn a_missing_shard_quarantines_the_package_and_installs_nothing() {
    let (root, store) = (sharded(), store());
    fs::remove_file(root.join("model-2.safetensors")).unwrap();
    let staged = stage(&root, &preview(&root).unwrap(), &store, "p1", &mut |_| true).unwrap();
    let report = check(staged.dir(), staged.manifest()).unwrap();
    assert_eq!(report.verdict, Verdict::Incomplete);
    let approval = ScanOverride {
        model: id(),
        sha256: staged.manifest().digest().unwrap(),
        finding_ids: report.findings.iter().map(|f| f.finding.id.clone()).collect(),
        confirmed_at_unix: 1,
    };
    let PackageOutcome::Quarantined(at) = finish(&store, &staged, &report, &id(), &[approval]).unwrap() else { panic!("installed") };
    assert!(at.join("model-1.safetensors").is_file());
    assert!(staged.manifest().files().iter().all(|f| !store.store_path(&f.sha256).exists()));
}

#[test]
fn a_suspicious_package_needs_the_approval_of_this_package() {
    let (root, store) = (sharded(), store());
    put(&root, "config.json", br#"{"_target_":"os.system"}"#);
    let seen = preview(&root).unwrap();
    let staged = stage(&root, &seen, &store, "p1", &mut |_| true).unwrap();
    let report = check(staged.dir(), staged.manifest()).unwrap();
    assert_eq!(report.verdict, Verdict::Suspicious);
    let approval = ScanOverride {
        model: id(),
        sha256: staged.manifest().digest().unwrap(),
        finding_ids: report.findings.iter().map(|f| f.finding.id.clone()).collect(),
        confirmed_at_unix: 1,
    };
    assert!(matches!(finish(&store, &staged, &report, &id(), &[approval]).unwrap(), PackageOutcome::Installed));
}

#[test]
fn a_cancel_leaves_nothing_behind() {
    let (root, store) = (sharded(), store());
    let seen = preview(&root).unwrap();
    assert!(stage(&root, &seen, &store, "p1", &mut |_| false).is_err());
    assert_eq!(staged_entries(&store), 0);
}

#[test]
fn a_file_changed_after_the_preview_is_refused() {
    let (root, store) = (sharded(), store());
    let seen = preview(&root).unwrap();
    put(&root, "config.json", b"{\"a\":1}");
    assert!(stage(&root, &seen, &store, "p1", &mut |_| true).is_err());
    assert_eq!(staged_entries(&store), 0);
}

#[test]
fn a_symlink_refuses_the_folder() {
    let root = sharded();
    std::os::unix::fs::symlink("/etc/hostname", root.join("notes.txt")).unwrap();
    assert!(preview(&root).is_err());
}

#[test]
fn pickle_weights_need_conversion_and_a_disguised_one_is_refused() {
    let (root, store) = (tmp("src"), store());
    put(&root, "model.bin", &[0x80, 0x04, 1]);
    let seen = preview(&root).unwrap();
    assert!(seen.needs_conversion);
    assert!(stage(&root, &seen, &store, "p1", &mut |_| true).is_err());

    put(&root, "model.safetensors", &[0x80, 0x04, 1]);
    let staged = stage(&root, &preview(&root).unwrap(), &store, "p2", &mut |_| true).unwrap();
    assert_eq!(check(staged.dir(), staged.manifest()).unwrap().verdict, Verdict::Error);
}
