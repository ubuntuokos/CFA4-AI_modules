// SPDX-License-Identifier: GPL-3.0-or-later
//! The program the Qt panel runs: save, reopen, versions, import and export without a video project.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

fn run(args: &[&str], stdin: &str) -> (Option<i32>, Value) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cfa4-music-compose")).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    // A command that ignores stdin may exit before it is written.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    let out = child.wait_with_output().unwrap();
    (out.status.code(), serde_json::from_slice(&out.stdout).unwrap())
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn a_project_is_saved_edited_reopened_and_exported() {
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("song.cfamusic");
    let new = ["new", "--id", "p1", "--title", "Dal", "--start-mode", "vocal_song", text(&package)];
    assert_eq!(run(&new, "").0, Some(0));
    let (code, reply) = run(&new, "");
    assert_eq!((code, reply["ok"].as_bool()), (Some(1), Some(false)), "an existing file is kept");

    let edit = r#"{"label":"első","tempoMilliBpm":96000,"key":"a-moll","lyrics":"sor"}"#;
    assert_eq!(run(&["edit", text(&package)], edit).0, Some(0));
    let audio = dir.path().join("take.wav");
    std::fs::write(&audio, b"RIFF bytes").unwrap();
    let (code, reply) = run(&["import", "--kind", "audio", text(&package), text(&audio)], "");
    assert_eq!(code, Some(0), "{reply}");
    let asset = reply["project"]["assets"][0]["sha256"].as_str().unwrap().to_owned();
    std::fs::remove_file(&audio).unwrap();

    let (_, reply) = run(&["info", text(&package)], "");
    assert_eq!(reply["project"]["versions"][0]["tempo_milli_bpm"], 96000);
    assert_eq!(reply["project"]["start_mode"], "vocal_song");
    let out = dir.path().join("out.wav");
    assert_eq!(run(&["export", "--asset", &asset, text(&package), text(&out)], "").0, Some(0));
    assert_eq!(std::fs::read(&out).unwrap(), b"RIFF bytes");
}

#[test]
fn bad_requests_are_refused_and_keep_the_package() {
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("song.cfamusic");
    run(&["new", "--id", "p", "--title", "T", "--start-mode", "instrumental", text(&package)], "");
    let before = std::fs::read(&package).unwrap();
    assert_eq!(run(&["edit", text(&package)], r#"{"label":"","tempoMilliBpm":0,"key":"","lyrics":""}"#).0, Some(1));
    assert_eq!(run(&["select", "--version", "7", text(&package)], "").0, Some(1));
    assert_eq!(run(&["import", "--kind", "video", text(&package), text(&package)], "").0, Some(2));
    assert_eq!(run(&["frobnicate"], "").0, Some(2));
    assert_eq!(std::fs::read(&package).unwrap(), before);
}
