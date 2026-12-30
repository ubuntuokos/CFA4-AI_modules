// SPDX-License-Identifier: GPL-3.0-or-later
//! The `cfa4-screenplay` program as the studio panel calls it.

use std::io::Write;
use std::process::{Command, Stdio};

use cfa4_screenplay::{Profile, fountain, text};
use serde_json::Value;

fn run(args: &[&str], input: &[u8]) -> (Value, i32) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cfa4-screenplay")).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    // A command that does not read its input may close the pipe early.
    let _ = child.stdin.take().unwrap().write_all(input);
    let output = child.wait_with_output().unwrap();
    (serde_json::from_slice(&output.stdout).unwrap(), output.status.code().unwrap())
}

#[test]
fn import_check_export() {
    let (imported, code) = run(&["import", "--format", "fountain", "--story-id", "p1-script"], b"INT. A - DAY\n\nSzia.\n");
    assert_eq!(code, 0, "{imported}");
    assert_eq!(imported["document"]["story_id"], "p1-script");
    let doc = imported["document"].to_string();
    let (checked, code) = run(&["check"], doc.as_bytes());
    assert_eq!(code, 0);
    assert_eq!(checked["contentHash"], imported["contentHash"]);
    let (exported, code) = run(&["export", "--format", "fdx"], doc.as_bytes());
    assert_eq!(code, 0);
    assert!(exported["text"].as_str().unwrap().contains("Szia."));
}

#[test]
fn new_document() {
    let (reply, code) = run(&["new", "--story-id", "s", "--profile", "TV_MOVIE"], b"");
    assert_eq!(code, 0);
    assert_eq!(reply["document"]["profile"], "TV_MOVIE");
}

#[test]
fn failures_are_json() {
    let (reply, code) = run(&["import", "--format", "fountain"], b"INT. A\n\n[[x]]\n");
    assert_eq!((code, reply["error"]["code"].as_str()), (1, Some("FIDELITY")));
    assert!(!reply["error"]["losses"].as_array().unwrap().is_empty());
    let (reply, code) = run(&["check"], b"{}");
    assert_eq!((code, reply["error"]["code"].as_str()), (1, Some("INVALID")));
    let (reply, code) = run(&["check"], &[0xff, 0xfe]);
    assert_eq!((code, reply["error"]["code"].as_str()), (1, Some("INVALID")));
    for args in [&["import"][..], &["nope"], &["new"], &["check", "--profile", "X"], &["export", "--format"]] {
        let (reply, code) = run(args, b"{}");
        assert_eq!((code, reply["error"]["code"].as_str()), (2, Some("USAGE")), "{args:?}");
    }
}

#[test]
fn revise_keeps_what_did_not_change() {
    let (imported, _) = run(&["import", "--format", "fountain"], b"INT. A - DAY\n\nFirst.\n\nSecond.\n");
    let base = imported["document"].clone();
    let request = serde_json::json!({"base": base, "fountain": "INT. A - DAY\n\nSecond.\n\nThird.\n\nEXT. B - DAY\n"});
    let (revised, code) = run(&["revise"], request.to_string().as_bytes());
    assert_eq!(code, 0, "{revised}");
    let doc = &revised["document"];
    assert_eq!(doc["revision"], 2);
    assert_eq!(doc["provenance"]["parent_sha256"], imported["contentHash"]);
    assert_eq!(doc["scenes"][0]["id"], base["scenes"][0]["id"]);
    assert_eq!(doc["scenes"][1]["id"], "scene-000002");
    let (second, third) = (&doc["scenes"][0]["elements"][0], &doc["scenes"][0]["elements"][1]);
    assert_eq!(*second, base["scenes"][0]["elements"][1]);
    assert_eq!(third["origin"], "USER");
    assert_eq!(third["id"], "el-000003");

    let (forked, code) = run(&["fork", "--branch-id", "alt"], doc.to_string().as_bytes());
    assert_eq!(code, 0, "{forked}");
    assert_eq!(forked["document"]["branch_id"], "alt");
    assert_eq!(forked["document"]["revision"], 1);
    assert_eq!(forked["document"]["provenance"]["parent_sha256"], revised["contentHash"]);
}

#[test]
fn index_lists_characters_and_locations() {
    let script = "INT./EXT. CAR - NIGHT\n\nANNA (V.O.)\nHi.\n\nint. kitchen - day\n\nAnna comes in.\n\n@Anna\nHello.\n\nBÉLA\nHey.\n\nINT. CAR - DAY\n";
    let (imported, code) = run(&["import", "--format", "fountain", "--allow-loss"], script.as_bytes());
    assert_eq!(code, 0, "{imported}");
    let (reply, code) = run(&["index"], imported["document"].to_string().as_bytes());
    assert_eq!(code, 0, "{reply}");
    let names =
        |key: &str| reply[key].as_array().unwrap().iter().map(|e| (e["name"].as_str().unwrap(), e["scenes"].as_array().unwrap().len())).collect::<Vec<_>>();
    assert_eq!(names("characters"), [("ANNA", 2), ("BÉLA", 1)]);
    assert_eq!(names("locations"), [("CAR", 2), ("KITCHEN", 1)]);
}

#[test]
fn scenes_are_listed_and_moved() {
    let script = "INT. KITCHEN - NIGHT\n\nANNA\nHi.\n\nEXT. GARDEN - DAY\n\nBEN\nHey.\n";
    let (imported, code) = run(&["import", "--format", "fountain"], script.as_bytes());
    assert_eq!(code, 0, "{imported}");
    let doc = imported["document"].to_string();
    let (reply, _) = run(&["index"], doc.as_bytes());
    let second = &reply["scenes"][1];
    assert_eq!((&second["location"], &second["time"], &second["characters"][0]), (&"GARDEN".into(), &"DAY".into(), &"BEN".into()));

    let id = second["id"].as_str().unwrap();
    let (moved, code) = run(&["move-scene", "--scene-id", id, "--by", "-5"], doc.as_bytes());
    assert_eq!(code, 0, "{moved}");
    assert_eq!(moved["document"]["scenes"][0]["id"], id);
    let (reply, code) = run(&["move-scene", "--scene-id", "none", "--by", "1"], doc.as_bytes());
    assert_eq!((code, reply["error"]["code"].as_str()), (1, Some("INVALID")));
}

#[test]
fn text_export_uses_the_screenplay_layout() {
    let source = "INT. ROOM - DAY\n\nANNA\n(quietly)\nWe wait here until the others come back to us.\n\n> CUT TO:\n";
    let imported = fountain::import(source, Profile::Feature, false).unwrap().0;
    let (out, receipt) = text::export(&imported, false).unwrap();
    assert!(!receipt.is_lossy());
    let expected = format!(
        "INT. ROOM - DAY\n\n{c}ANNA\n{p}(quietly)\n{d}We wait here until the others come\n{d}back to us.\n\n{t}CUT TO:\n",
        c = " ".repeat(22),
        p = " ".repeat(16),
        d = " ".repeat(10),
        t = " ".repeat(53),
    );
    assert_eq!(out, expected);
}

#[test]
fn project_type_and_language_change_without_losing_the_script() {
    let (made, _) = run(&["import", "--format", "fountain", "--story-id", "s", "--profile", "MUSIC_VIDEO", "--language", "hu"], b"INT. A - DAY\n\nSzia.\n");
    assert_eq!((made["document"]["profile"].as_str(), made["document"]["language"].as_str()), (Some("MUSIC_VIDEO"), Some("hu")));
    let doc = made["document"].to_string();
    let (changed, code) = run(&["settings", "--profile", "ANIMATION"], doc.as_bytes());
    assert_eq!(code, 0, "{changed}");
    assert_eq!((changed["document"]["profile"].as_str(), changed["document"]["language"].as_str()), (Some("ANIMATION"), Some("hu")));
    assert_eq!(changed["document"]["scenes"], made["document"]["scenes"]);
    assert_eq!(run(&["settings", "--language", "h u"], doc.as_bytes()).1, 1);
}

#[test]
fn story_development_is_kept_and_its_loss_reported() {
    let (made, _) = run(&["new", "--story-id", "s"], b"");
    let request =
        serde_json::json!({"base": made["document"], "development": {"logline": "Egy sor.\nMég egy.", "notes": [{"kind": "ENDING", "title": "Másik vég"}]}});
    let (developed, code) = run(&["develop"], request.to_string().as_bytes());
    assert_eq!(code, 0, "{developed}");
    assert_eq!(developed["document"]["revision"], 2);
    let doc = developed["document"].to_string();
    let (refused, code) = run(&["export", "--format", "fountain"], doc.as_bytes());
    assert_eq!((code, refused["error"]["code"].as_str()), (1, Some("FIDELITY")));
    // Editing the script keeps it.
    let request = serde_json::json!({"base": developed["document"], "fountain": "INT. A - DAY\n"});
    let (revised, _) = run(&["revise"], request.to_string().as_bytes());
    assert_eq!(revised["document"]["development"]["logline"], "Egy sor.\nMég egy.");
    let request = serde_json::json!({"base": made["document"], "development": {"notes": [{"kind": "ACT", "title": " "}]}});
    assert_eq!(run(&["develop"], request.to_string().as_bytes()).1, 1);
}
