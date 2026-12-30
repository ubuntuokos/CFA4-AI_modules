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
    ManifestFile { file_name: name.into(), kind, role: None, sha256, size_bytes }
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
    for name in [
        "modeling.py",
        "pytorch_model.bin",
        "../config.json",
        "a/../b.json",
        "/a.json",
        "a//b.json",
        "a/.hidden.json",
        "a\\b.json",
        "a/b/c/d/e.json",
        ".hidden.json",
        "",
    ] {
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
    for text in ["", "[]", "{\"version\":3,\"files\":[]}", "{\"version\":1,\"files\":[],\"x\":1}"] {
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

#[test]
fn folders_verify_and_the_roles_follow_the_names() {
    let m = ModelManifest::new(vec![
        file("unet/model.safetensors", FileKind::Weights(ModelFormat::Safetensors), WEIGHTS),
        file("unet/config.json", FileKind::Data, CONFIG),
        file("text_encoder/config.json", FileKind::Data, CONFIG),
        file("model.safetensors.index.json", FileKind::Data, CONFIG),
        file("tokenizer/vocab.json", FileKind::Data, CONFIG),
        file("adapter_model.safetensors", FileKind::Weights(ModelFormat::Safetensors), WEIGHTS),
    ])
    .unwrap();
    let roles: Vec<_> = m.files().iter().map(|f| (f.file_name.as_str(), f.role.unwrap())).collect();
    assert_eq!(
        roles,
        [
            ("adapter_model.safetensors", FileRole::Adapter),
            ("model.safetensors.index.json", FileRole::Index),
            ("text_encoder/config.json", FileRole::Config),
            ("tokenizer/vocab.json", FileRole::Tokenizer),
            ("unet/config.json", FileRole::Config),
            ("unet/model.safetensors", FileRole::Weights),
        ]
    );
    let d = Dir::new("folders");
    for f in m.files() {
        std::fs::create_dir_all(d.0.join(&f.file_name).parent().unwrap()).unwrap();
        d.write(&f.file_name, if matches!(f.kind, FileKind::Data) { CONFIG } else { WEIGHTS });
    }
    m.verify(&d.0).unwrap();
    assert_eq!(ModelManifest::parse(&serde_json::to_string(&m).unwrap()).unwrap(), m);

    std::fs::create_dir(d.0.join("extra")).unwrap();
    assert!(m.verify(&d.0).is_err(), "unlisted folder");
    std::fs::remove_dir(d.0.join("extra")).unwrap();

    let outside = Dir::new("folders-target");
    std::fs::rename(d.0.join("unet"), outside.0.join("unet")).unwrap();
    std::os::unix::fs::symlink(outside.0.join("unet"), d.0.join("unet")).unwrap();
    assert!(m.verify(&d.0).is_err(), "symlinked folder");
}

#[test]
fn case_collisions_and_file_folder_clashes_are_refused() {
    let data = |names: &[&str]| {
        let mut files = vec![weights()];
        files.extend(names.iter().map(|n| file(n, FileKind::Data, CONFIG)));
        ModelManifest::new(files)
    };
    assert!(data(&["a/config.json", "b/config.json"]).is_ok(), "identical bytes in two folders");
    assert!(data(&["a/x.json", "A/y.json"]).is_err());
    assert!(data(&["a/x.json", "a/X.json"]).is_err());
    assert!(data(&["a.json", "a.json/b.json"]).is_err());
}

#[test]
fn layout_1_keeps_its_meaning_and_layout_2_needs_roles() {
    let (w, size) = sha256_reader(WEIGHTS).unwrap();
    let entry = |name: &str, role: &str| {
        format!(r#"{{"file_name":"{name}","kind":{{"weights":"safetensors"}},{role}"sha256":"{w}","size_bytes":{size}}}"#, w = w.as_str())
    };
    let text = |version: u32, file: String| format!(r#"{{"version":{version},"files":[{file}]}}"#);
    let old = ModelManifest::parse(&text(1, entry("m.safetensors", ""))).unwrap();
    assert_eq!((old.version(), old.files()[0].role), (1, None));
    let new = ModelManifest::new(vec![old.files()[0].clone()]).unwrap();
    assert_ne!(new.digest().unwrap(), old.digest().unwrap());
    assert!(ModelManifest::parse(&text(1, entry("a/m.safetensors", ""))).is_err());
    assert!(ModelManifest::parse(&text(1, entry("m.safetensors", r#""role":"weights","#))).is_err());
    assert!(ModelManifest::parse(&text(2, entry("m.safetensors", ""))).is_err());
    assert!(ModelManifest::parse(&text(2, entry("m.safetensors", r#""role":"config","#))).is_err());
    assert!(ModelManifest::parse(&text(2, entry("m.safetensors", r#""role":"weights","#))).is_ok());
}
