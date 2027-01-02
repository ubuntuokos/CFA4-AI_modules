use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let p = std::env::temp_dir().join(format!("cfa4-conv-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

/// One F32 tensor `w` with these bytes.
fn weights(data: [u8; 4]) -> Vec<u8> {
    let json = br#"{"w":{"dtype":"F32","shape":[1],"data_offsets":[0,4]}}"#;
    let mut v = (json.len() as u64).to_le_bytes().to_vec();
    v.extend_from_slice(json);
    v.extend_from_slice(&data);
    v
}

/// A stand-in launcher: writes `output` where the real converter would and prints `report`.
fn convert(output: &[u8], report: &str) -> (Result<Converted, ModelError>, PathBuf) {
    let dir = tmp("run");
    let (source, work, made) = (dir.join("m.pt"), dir.join("work"), dir.join("made"));
    fs::write(&source, b"pickle").unwrap();
    fs::write(&made, output).unwrap();
    fs::create_dir_all(&work).unwrap();
    let launcher = dir.join("launch");
    let script = format!("#!/bin/sh\nfor a; do last=\"$a\"; done\ncp '{}' \"$last\"\necho warning\necho '{report}'\n", made.display());
    fs::write(&launcher, script).unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let converter = Converter { launcher, python: PathBuf::from("/venv/bin/python"), timeout: Duration::from_secs(20) };
    (converter.convert(&source, &work), source)
}

fn report(name: &str, dtype: &str, data: [u8; 4]) -> String {
    let hash = sha256_reader(&data[..]).unwrap().0;
    format!(
        r#"{{"ok":true,"torch":"2","tensors":[{{"name":"{name}","dtype":"{dtype}","shape":[1],"sha256":"{}"}}],"shared":[],"dropped":["epoch"]}}"#,
        hash.as_str()
    )
}

#[test]
fn an_output_that_matches_the_source_is_accepted() {
    let (done, source) = convert(&weights([1, 2, 3, 4]), &report("w", "F32", [1, 2, 3, 4]));
    let done = done.unwrap();
    assert_eq!((done.tensors, done.dropped.as_slice()), (1, &["epoch".to_owned()][..]));
    assert_eq!(fs::read(source).unwrap(), b"pickle");
    assert_eq!(sha256_file(&done.output).unwrap().0, done.sha256);
}

#[test]
fn any_difference_is_no_result() {
    for (output, said) in [
        (weights([1, 2, 3, 4]), report("w", "F32", [9, 2, 3, 4])),
        (weights([1, 2, 3, 4]), report("w", "I32", [1, 2, 3, 4])),
        (weights([1, 2, 3, 4]), report("other", "F32", [1, 2, 3, 4])),
        (b"not safetensors".to_vec(), report("w", "F32", [1, 2, 3, 4])),
        (weights([1, 2, 3, 4]), r#"{"ok":false,"error":"Weights only load failed"}"#.to_owned()),
        (weights([1, 2, 3, 4]), "not json".to_owned()),
    ] {
        assert!(convert(&output, &said).0.is_err(), "{said}");
    }
}

#[test]
fn a_converter_that_dies_says_how() {
    let dir = tmp("dies");
    let (source, work, launcher) = (dir.join("m.pt"), dir.join("work"), dir.join("launch"));
    fs::write(&source, b"pickle").unwrap();
    fs::create_dir_all(&work).unwrap();
    fs::write(&launcher, "#!/bin/sh\nhead -c 100000 /dev/zero | tr '\\0' x >&2\necho ' last words' >&2\nexit 3\n").unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let converter = Converter { launcher, python: PathBuf::from("/venv/bin/python"), timeout: Duration::from_secs(20) };
    let said = converter.convert(&source, &work).unwrap_err().to_string();
    assert!(said.contains("exit status: 3") && said.contains("last words"), "{said}");
    assert!(said.len() < 3000, "only the end is kept");
}

/// The real chain (sandbox, pinned torch), when the environment is there:
/// `CFA4_CONVERT_LAUNCHER`, `CFA4_CONVERT_PYTHON`, `CFA4_CONVERT_SAMPLE` (a clean pickle file).
#[test]
fn the_real_converter_converts_the_sample() {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let (Some(launcher), Some(python), Some(sample)) = (var("CFA4_CONVERT_LAUNCHER"), var("CFA4_CONVERT_PYTHON"), var("CFA4_CONVERT_SAMPLE")) else {
        return;
    };
    let converter = Converter { launcher, python, timeout: Duration::from_secs(300) };
    let done = converter.convert(&sample, &tmp("real")).unwrap();
    assert!(done.tensors > 0);
}
