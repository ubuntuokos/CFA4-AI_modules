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
