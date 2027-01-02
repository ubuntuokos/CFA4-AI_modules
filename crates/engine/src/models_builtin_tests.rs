//! CFA4-MODEL-MANAGER-001 16.5: AC-57, AC-58.

use serde_json::{Value, json};

use crate::Session;

fn entries(s: &mut Session) -> Vec<Value> {
    s.execute("models.builtin.list", json!({})).unwrap()["entries"].as_array().unwrap().clone()
}

#[test]
fn the_list_holds_the_three_packages_without_a_database() {
    let mut s = Session::default();
    let list = entries(&mut s);
    assert!(list.len() >= 3);
    for e in &list {
        assert!(e["size"].as_u64().unwrap() > 0, "{e}");
        let rec: cfa4_ai_models::ModelRecord = serde_json::from_value(e["record"].clone()).unwrap();
        rec.validate().unwrap();
        assert_eq!(e["accepted"], false, "{e}");
        assert_eq!(e["approved"], false, "{e}");
    }
    for module in ["transcript.generate", "audio.vad", "tts.voices"] {
        assert!(list.iter().any(|e| e["module"] == module), "{module}");
    }
}

#[test]
fn only_a_human_accepts_and_a_parameter_accepts_nothing() {
    let mut s = Session::default();
    for e in entries(&mut s) {
        let rec = json!({"record": e["record"]});
        assert!(matches!(s.execute("models.license.accept", rec.clone()), Err(crate::EngineError::HumanOnly(_))));
        let command = e["download"]["command"].as_str().unwrap().to_owned();
        let mut params = e["download"]["params"].clone();
        params["licenseAccepted"] = json!(true);
        if s.is_enabled(&command) && e["installed"] == false {
            let err = s.execute(&command, params).unwrap_err().to_string();
            assert!(err.contains("MODEL_NOT_ACCEPTED") || err.contains("not available in this build"), "{command}: {err}");
        }
        s.execute_human("models.license.accept", rec).unwrap();
    }
    assert!(entries(&mut s).iter().all(|e| e["accepted"] == true));
}

#[test]
fn a_look_alike_of_a_built_in_record_with_a_clear_licence_is_not_accepted() {
    let mut s = Session::default();
    let mut rec = entries(&mut s)[0]["record"].clone();
    rec["family"] = json!("Other");
    assert!(s.execute_human("models.license.accept", json!({"record": rec})).is_err());
}

fn approve(s: &mut Session, module: &str) -> Value {
    let e = entries(s).into_iter().find(|e| e["module"] == module).unwrap();
    let params = json!({"record": e["record"], "module": module});
    s.execute_human("models.license.accept", json!({"record": e["record"]})).unwrap();
    s.execute_human("models.run.approve", params.clone()).unwrap();
    params
}

/// AC-59: no model is loaded without the approval; other weights and a revoked approval refuse.
#[test]
fn a_model_runs_only_while_its_weights_are_approved() {
    use crate::models_builtin::{TRANSCRIBE, VAD, VOICES, require_run, whisper_record};
    let mut s = Session::default();
    let records = [
        (TRANSCRIBE, whisper_record(&cfa4_speech::models::catalogue()[0]).unwrap()),
        (VAD, crate::silence::vad_record().unwrap()),
        (VOICES, crate::narration::package_record().unwrap()),
    ];
    for (module, rec) in &records {
        let err = require_run(&s, rec, module, "x").unwrap_err().to_string();
        assert!(err.contains("MODEL_NOT_APPROVED"), "{err}");
    }
    let err = s.execute("audio.detectSpeech", json!({"detector": "silero"})).unwrap_err().to_string();
    assert!(err.contains("MODEL_NOT_APPROVED") || !cfg!(feature = "silero"), "{err}");
    let params = approve(&mut s, VAD);
    require_run(&s, &records[1].1, VAD, "x").unwrap();
    // the approval is per module and per weights
    assert!(require_run(&s, &records[1].1, VOICES, "x").is_err());
    let mut other = records[1].1.clone();
    other.artifacts[0].sha256 = cfa4_ai_models::Sha256Hex::parse(&"0".repeat(64)).unwrap();
    assert!(require_run(&s, &other, VAD, "x").is_err());
    s.execute_human("models.run.revoke", params).unwrap();
    assert!(require_run(&s, &records[1].1, VAD, "x").is_err());
}

/// AC-62: a built-in formant voice needs no approval; a natural voice does.
#[test]
fn a_built_in_voice_needs_no_approval() {
    let mut s = Session::default();
    s.execute("tts.render", json!({"text": "Hello.", "voice": "basic-female", "wait": true})).unwrap();
    let err = s.execute("tts.render", json!({"text": "Hello.", "voice": "kokoro-heart", "wait": true})).unwrap_err().to_string();
    assert!(err.contains("MODEL_NOT_APPROVED"), "{err}");
    approve(&mut s, crate::models_builtin::VOICES);
    // allowed now: what is left is the engine's own answer about the package or the build
    if let Err(e) = s.execute("tts.render", json!({"text": "Hello again.", "voice": "kokoro-heart", "wait": true})) {
        assert!(!e.to_string().contains("MODEL_NOT_APPROVED"), "{e}");
    }
}

/// AC-63: deleting a model takes its approval with it, and never follows a link out of the folder.
#[test]
fn deleting_a_built_in_model_stays_inside_its_folder() {
    let root = std::env::temp_dir().join(format!("cfa4-remove-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (dir, outside) = (root.join("m"), root.join("outside"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&outside, b"keep").unwrap();
    std::fs::write(dir.join("a"), b"x").unwrap();
    std::fs::write(dir.join("mine.txt"), b"x").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("b")).unwrap();
    assert_eq!(crate::models_builtin::delete_files(&root, "m", &["a", "b", "missing"], "t").unwrap(), 2);
    assert!(outside.is_file() && dir.join("mine.txt").is_file() && !dir.join("a").exists());
    std::os::unix::fs::symlink(&dir, root.join("linked")).unwrap();
    assert!(crate::models_builtin::delete_files(&root, "linked", &["mine.txt"], "t").is_err());
    assert!(dir.join("mine.txt").is_file());
    let _ = std::fs::remove_dir_all(&root);
}
