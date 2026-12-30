use std::io::Write;
use std::path::PathBuf;

use cfa4_ai_runtime_api::{ModelManifest, ModelRegistry, ModelState, RuntimeError, sha256_file};

use crate::LocalModelRegistry;

fn temp_file(tag: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cfa4-modelreg-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let p = dir.join("m.gguf");
    std::fs::File::create(&p).and_then(|mut f| f.write_all(bytes)).expect("write");
    p
}

fn manifest(id: &str, path: PathBuf, bytes: &[u8], hash: bool) -> ModelManifest {
    ModelManifest {
        id: id.into(),
        display_name: id.into(),
        file_size_bytes: bytes.len() as u64,
        sha256: hash.then(|| sha256_file(&path).expect("hash")),
        local_path: path,
        format: "gguf".into(),
        source_uri: Some("https://example.org/never-opened".into()),
        model_license: Some("Apache-2.0".into()),
        accepted_license: false,
        user_installed: true,
        runtime_compatibility: vec!["magnitude".into()],
        task_capabilities: vec!["text-generation".into()],
    }
}

#[tokio::test]
async fn licence_gates_ready_and_acceptance_is_explicit() {
    let b = b"GGUF-test-bytes";
    let reg = LocalModelRegistry::new();
    let id = reg.register_local(manifest("m1", temp_file("lic", b), b, true)).await.expect("register");
    assert_eq!(reg.inspect(&id).await.expect("inspect").state, ModelState::LicensePending);
    reg.accept_license(&id).expect("accept");
    assert_eq!(reg.inspect(&id).await.expect("inspect").state, ModelState::Ready);
}

#[tokio::test]
async fn changed_file_is_a_hash_mismatch_and_a_deleted_file_is_missing() {
    let b = b"original-bytes!!";
    let path = temp_file("chg", b);
    let reg = LocalModelRegistry::new();
    let id = reg.register_local(manifest("m2", path.clone(), b, true)).await.expect("register");
    reg.accept_license(&id).expect("accept");
    assert_eq!(reg.inspect(&id).await.expect("i").state, ModelState::Ready);
    std::fs::write(&path, b"tampered-bytes!!").expect("tamper");
    assert_eq!(reg.inspect(&id).await.expect("i").state, ModelState::HashMismatch);
    std::fs::remove_file(&path).expect("rm");
    assert_eq!(reg.inspect(&id).await.expect("i").state, ModelState::MissingFiles);
}

#[tokio::test]
async fn bad_registrations_are_refused() {
    let b = b"x";
    let reg = LocalModelRegistry::new();
    let path = temp_file("bad", b);
    let mut m = manifest("m3", path.clone(), b, false);
    m.user_installed = false;
    assert!(matches!(reg.register_local(m).await, Err(RuntimeError::SecurityRejected(_))));
    let mut m = manifest("m3", path.clone(), b, false);
    m.local_path = PathBuf::from("relative/model.gguf");
    assert!(matches!(reg.register_local(m).await, Err(RuntimeError::InvalidRequest(_))));
    let ok = manifest("m3", path.clone(), b, false);
    reg.register_local(ok.clone()).await.expect("first");
    assert!(matches!(reg.register_local(ok).await, Err(RuntimeError::InvalidRequest(_))));
}

#[tokio::test]
async fn unregister_keeps_the_file_and_unknown_ids_are_errors() {
    let b = b"keepme";
    let path = temp_file("unreg", b);
    let reg = LocalModelRegistry::new();
    let id = reg.register_local(manifest("m4", path.clone(), b, false)).await.expect("register");
    reg.unregister(&id).await.expect("unregister");
    assert!(path.exists(), "the user's file must stay");
    assert!(reg.inspect(&id).await.is_err());
    assert!(reg.unregister(&id).await.is_err());
    assert!(reg.list().await.expect("list").is_empty());
}

#[tokio::test]
async fn estimate_is_a_labelled_heuristic_and_has_no_vram_without_a_device() {
    let b = vec![0u8; 1000];
    let reg = LocalModelRegistry::new();
    let id = reg.register_local(manifest("m5", temp_file("est", &b), &b, false)).await.expect("register");
    let e = reg.assess(&id, None).await.expect("assess");
    assert_eq!(e.model_bytes, 1000);
    assert_eq!(e.estimated_ram_bytes, Some(1200));
    assert_eq!(e.estimated_vram_bytes, None);
    assert_eq!(e.confidence, cfa4_ai_runtime_api::EstimateConfidence::Heuristic);
    let e = reg.assess(&id, Some("dev0".into())).await.expect("assess");
    assert_eq!(e.estimated_vram_bytes, Some(1200));
}

#[tokio::test]
async fn a_caller_cannot_pre_accept_and_the_acceptance_lives_in_the_model_manager() {
    let b = b"GGUF-preaccepted";
    let reg = LocalModelRegistry::new();
    let mut m = manifest("pre", temp_file("pre", b), b, true);
    m.accepted_license = true;
    let id = reg.register_local(m).await.expect("register");
    let st = reg.inspect(&id).await.expect("inspect");
    assert_eq!(st.state, ModelState::LicensePending, "registration never accepts");
    assert!(!st.manifest.accepted_license);
    reg.accept_license(&id).expect("accept");
    let st = reg.inspect(&id).await.expect("inspect");
    assert_eq!(st.state, ModelState::Ready);
    assert!(st.manifest.accepted_license);
}

#[tokio::test]
async fn an_unknown_licence_asks_for_acceptance_and_does_not_block() {
    let b = b"GGUF-nolicence";
    let reg = LocalModelRegistry::new();
    let mut m = manifest("nolic", temp_file("nolic", b), b, false);
    m.model_license = None;
    let id = reg.register_local(m).await.expect("register");
    assert_eq!(reg.inspect(&id).await.expect("i").state, ModelState::LicensePending);
    reg.accept_license(&id).expect("accept");
    assert_eq!(reg.inspect(&id).await.expect("i").state, ModelState::Ready);
}

#[tokio::test]
async fn the_hash_is_taken_from_the_file_when_missing_and_unregister_forgets_the_acceptance() {
    let b = b"GGUF-hashme";
    let path = temp_file("hashme", b);
    let reg = LocalModelRegistry::new();
    let id = reg.register_local(manifest("hm", path.clone(), b, false)).await.expect("register");
    let st = reg.inspect(&id).await.expect("i");
    assert_eq!(st.manifest.sha256, Some(sha256_file(&path).expect("hash")));
    reg.accept_license(&id).expect("accept");
    reg.unregister(&id).await.expect("unregister");
    let id = reg.register_local(manifest("hm", path.clone(), b, false)).await.expect("again");
    assert_eq!(reg.inspect(&id).await.expect("i").state, ModelState::LicensePending, "a new registration starts unaccepted");
    // Tampering after the hash was taken is caught.
    reg.accept_license(&id).expect("accept");
    std::fs::write(&path, b"GGUF-hashXXX").expect("tamper");
    assert_eq!(reg.inspect(&id).await.expect("i").state, ModelState::HashMismatch);
}

#[tokio::test]
async fn ids_and_formats_the_model_manager_refuses_are_refused_here_too() {
    let b = b"x";
    let reg = LocalModelRegistry::new();
    let path = temp_file("refuse", b);
    let mut m = manifest("Upper Case", path.clone(), b, false);
    assert!(matches!(reg.register_local(m.clone()).await, Err(RuntimeError::InvalidRequest(_))));
    m.id = "ok-id".into();
    m.format = "pickle".into();
    assert!(matches!(reg.register_local(m).await, Err(RuntimeError::InvalidRequest(_))));
    assert!(reg.accept_license("missing").is_err());
}

#[tokio::test]
async fn audio_registration_refuses_a_missing_sha256() {
    let b = b"onnx-bytes";
    let path = temp_file("aud", b);
    let mut m = manifest("piper-hu", path, b, false);
    m.format = "onnx".into();
    m.task_capabilities = vec!["tts".into()];
    let reg = LocalModelRegistry::new();
    assert!(matches!(reg.register_local(m).await, Err(RuntimeError::ModelIntegrity(_))));
}

#[test]
fn a_gguf_record_carries_what_the_file_says_about_its_quantization() {
    let mut b = b"GGUF".to_vec();
    b.extend_from_slice(&3u32.to_le_bytes());
    b.extend_from_slice(&0u64.to_le_bytes()); // tensors
    b.extend_from_slice(&1u64.to_le_bytes()); // metadata entries
    let key = b"general.file_type";
    b.extend_from_slice(&(key.len() as u64).to_le_bytes());
    b.extend_from_slice(key);
    b.extend_from_slice(&4u32.to_le_bytes()); // uint32
    b.extend_from_slice(&15u32.to_le_bytes()); // MOSTLY_Q4_K_M
    let record = super::record_of(&manifest("q", temp_file("q4", &b), &b, true)).expect("record");
    let artifact = &record.artifacts[0];
    assert_eq!((artifact.precision.as_deref(), artifact.quantization.as_deref()), (None, Some("q4_k_m")));

    let junk = b"GGUF-not-really";
    let record = super::record_of(&manifest("j", temp_file("junk", junk), junk, true)).expect("record");
    assert_eq!(record.artifacts[0].quantization, None);
}
