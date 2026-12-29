use std::path::PathBuf;

use super::*;

const WEIGHTS: &[u8] = b"\x02\0\0\0\0\0\0\0{}";
const CONFIG: &[u8] = b"{\"model_type\":\"llama\"}";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("cfa4-manifest-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.0.join(name), bytes).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn file(name: &str, kind: FileKind, bytes: &[u8]) -> ManifestFile {
    let (sha256, size_bytes) = sha256_reader(bytes).unwrap();
    ManifestFile { file_name: name.into(), kind, sha256, size_bytes }
}

fn weights() -> ManifestFile {
    file("model.safetensors", FileKind::Weights(ModelFormat::Safetensors), WEIGHTS)
}

fn manifest() -> ModelManifest {
    ModelManifest::new(vec![weights(), file("config.json", FileKind::Data, CONFIG)]).unwrap()
}

fn filled(name: &str) -> Dir {
    let d = Dir::new(name);
    d.write("model.safetensors", WEIGHTS);
    d.write("config.json", CONFIG);
    d
}

#[test]
fn exact_directory_verifies_and_json_round_trips() {
    let m = manifest();
    m.verify(&filled("ok").0).unwrap();
    let again = ModelManifest::parse(&serde_json::to_string(&m).unwrap()).unwrap();
    assert_eq!(again, m);
    assert_eq!(again.digest().unwrap(), m.digest().unwrap());
    assert_eq!(m.files()[0].file_name, "config.json");
}

#[test]
fn digest_follows_the_content() {
    let other = ModelManifest::new(vec![weights(), file("config.json", FileKind::Data, b"{}")]).unwrap();
    assert_ne!(other.digest().unwrap(), manifest().digest().unwrap());
}

#[test]
fn unsafe_entries_are_refused() {
    let data = |n: &str| ModelManifest::new(vec![weights(), file(n, FileKind::Data, CONFIG)]);
    for name in ["modeling.py", "pytorch_model.bin", "../config.json", "a/b.json", ".hidden.json", ""] {
        assert!(data(name).is_err(), "{name}");
    }
    for format in [ModelFormat::Pickle, ModelFormat::Hdf5, ModelFormat::Unknown] {
        assert!(ModelManifest::new(vec![file("w.safetensors", FileKind::Weights(format), WEIGHTS)]).is_err());
    }
    assert!(data("MODEL.safetensors").is_err(), "data file with a weights extension");
    assert!(ModelManifest::new(vec![weights(), weights()]).is_err(), "duplicate");
    assert!(ModelManifest::new(vec![file("config.json", FileKind::Data, CONFIG)]).is_err(), "no weights");
    assert!(ModelManifest::new(Vec::new()).is_err());
}

#[test]
fn hostile_manifest_text_is_an_error() {
    for text in ["", "[]", "{\"version\":2,\"files\":[]}", "{\"version\":1,\"files\":[],\"x\":1}"] {
        assert!(ModelManifest::parse(text).is_err(), "{text}");
    }
    assert!(ModelManifest::parse(&" ".repeat(MAX_MANIFEST_BYTES + 1)).is_err());
}

#[test]
fn a_changed_directory_is_refused() {
    let m = manifest();

    let d = filled("extra");
    d.write("modeling.py", b"import os");
    assert!(m.verify(&d.0).is_err());

    let d = filled("missing");
    std::fs::remove_file(d.0.join("config.json")).unwrap();
    assert!(m.verify(&d.0).is_err());

    let d = filled("changed");
    d.write("config.json", b"{\"model_type\":\"gpt42\"}");
    assert_eq!(m.verify(&d.0), Err(ModelError::HashMismatch("config.json".into())));

    let d = filled("subdir");
    std::fs::remove_file(d.0.join("config.json")).unwrap();
    std::fs::create_dir(d.0.join("config.json")).unwrap();
    assert!(m.verify(&d.0).is_err());

    let d = filled("link");
    let outside = Dir::new("link-target");
    outside.write("config.json", CONFIG);
    std::fs::remove_file(d.0.join("config.json")).unwrap();
    std::os::unix::fs::symlink(outside.0.join("config.json"), d.0.join("config.json")).unwrap();
    assert!(m.verify(&d.0).is_err());
}

#[test]
fn a_pickle_behind_a_safe_name_is_refused() {
    let zip = b"PK\x03\x04 torch archive";
    for kind in [FileKind::Data, FileKind::Weights(ModelFormat::Safetensors)] {
        let name = if kind == FileKind::Data { "vocab.json" } else { "extra.safetensors" };
        let m = ModelManifest::new(vec![weights(), file(name, kind, zip)]).unwrap();
        let d = Dir::new(name);
        d.write("model.safetensors", WEIGHTS);
        d.write(name, zip);
        assert!(m.verify(&d.0).is_err(), "{name}");
    }
}
