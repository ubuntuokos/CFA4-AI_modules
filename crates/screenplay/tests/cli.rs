// SPDX-License-Identifier: GPL-3.0-or-later
//! The `cfa4-screenplay` program as the studio panel calls it.

use std::io::Write;
use std::process::{Command, Stdio};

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
