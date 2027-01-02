//! AC-63 (CFA4-MODEL-MANAGER-001): deletion is the user's gesture, stays inside the model folder and
//! takes the approval with it.

use std::fs;
use std::path::PathBuf;

use serde_json::json;

use super::{builtins, delete_folder, remove_builtin};
use crate::{EngineError, Session};

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cfa4-models-remove-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn only_a_person_can_delete_a_model() {
    let mut s = Session::default();
    let refused = s.execute("models.remove", json!({"key": "openai/whisper-base"})).unwrap_err();
    assert!(matches!(refused, EngineError::HumanOnly(_)), "{refused}");
}

#[test]
fn a_builtin_package_goes_with_its_approval_and_choice() {
    let base = tmp("builtin");
    let b = builtins().unwrap().into_iter().next().unwrap();
    let dir = base.join(b.folder);
    fs::create_dir_all(&dir).unwrap();
    for name in &b.files {
        fs::write(dir.join(name), b"x").unwrap();
    }
    fs::write(base.join("other"), b"x").unwrap();
    let key = b.record.id.as_str().to_owned();
    let mut s = Session::default();
    s.prefs.model_run_approvals.approve(&b.record, crate::models_builtin::TRANSCRIBE, 1).unwrap();
    s.prefs.model_choices.insert("audio.transcribe".into(), crate::models_capability::ModelChoice { model: key.clone(), revision: "v1".into() });
    let usage = s.execute("models.usage", json!({"key": key})).unwrap();
    assert_eq!(usage["modules"], json!([crate::models_builtin::TRANSCRIBE]));
    assert_eq!(usage["capabilities"], json!(["audio.transcribe"]));
    let done = remove_builtin(&mut s, &b, &base).unwrap();
    assert_eq!(done["deletedFiles"], b.files.len());
    assert!(!dir.exists());
    assert!(base.join("other").is_file());
    assert!(!s.prefs.model_run_approvals.is_approved(&b.record, crate::models_builtin::TRANSCRIBE));
    assert!(s.prefs.model_choices.is_empty());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_linked_folder_is_not_followed() {
    let base = tmp("link");
    let outside = base.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("weights"), b"x").unwrap();
    std::os::unix::fs::symlink(&outside, base.join("model")).unwrap();
    assert!(delete_folder(&base.join("model"), &["weights"]).is_err());
    assert!(outside.join("weights").is_file());
    // a linked file loses only the link
    fs::create_dir_all(base.join("real")).unwrap();
    std::os::unix::fs::symlink(outside.join("weights"), base.join("real").join("weights")).unwrap();
    assert_eq!(delete_folder(&base.join("real"), &["weights"]).unwrap(), 1);
    assert!(outside.join("weights").is_file());
    assert!(delete_folder(&base.join("real"), &["../outside/weights"]).is_err());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_model_of_a_running_job_stays() {
    let mut s = Session::default();
    let job = crate::Job { id: 1, label: "x".into(), progress: Default::default(), result: Default::default() };
    s.jobs.push(job);
    s.model_jobs.push((1, "test/busy".into()));
    let err = s.execute_human("models.remove", json!({"key": "test/busy"})).unwrap_err();
    assert!(err.to_string().contains("MODEL_IN_USE"), "{err}");
}
