// SPDX-License-Identifier: GPL-3.0-or-later
//! The program with the mock worker: a new version and asset appear, the old ones stay.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use cfa4_music_compose::{MusicProject, StartMode, open, save};
use serde_json::Value;

/// The worker is built beside this program (`cargo test --workspace` or `cargo build -p`).
fn worker() -> Option<PathBuf> {
    let bin = Path::new(env!("CARGO_BIN_EXE_cfa4-music-generate")).with_file_name("cfa4-audio-runtime-worker");
    bin.is_file().then_some(bin)
}

fn run(args: &[&str], stdin: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cfa4-music-generate")).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap()
}

#[test]
fn a_generation_adds_a_version_and_keeps_the_project_on_failure() {
    let Some(worker) = worker() else {
        eprintln!("skipped: cfa4-audio-runtime-worker is not built");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("g.cfamusic");
    let project = MusicProject::new("g", "G", StartMode::Instrumental).unwrap();
    save(&package, &project, &BTreeMap::new()).unwrap();
    let args = ["--mock", "--worker", worker.to_str().unwrap(), "--model", dir.path().to_str().unwrap(), package.to_str().unwrap()];

    let before = std::fs::read(&package).unwrap();
    let reply = run(&args, r#"{"prompt":" "}"#);
    assert_eq!(reply["ok"], false, "{reply}");
    assert_eq!(std::fs::read(&package).unwrap(), before);

    for n in 1..=2 {
        let reply = run(&args, r#"{"prompt":"calm strings","durationSeconds":5,"seed":7}"#);
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["project"]["current"], n);
    }
    let (project, files) = open(&package, &dir.path().join("out")).unwrap();
    assert_eq!(project.versions().len(), 2);
    let version = project.current().unwrap();
    let generation = version.generation.as_ref().unwrap();
    assert_eq!((generation.prompt.as_str(), generation.seed), ("calm strings", 7));
    assert_eq!(generation.params["duration_seconds"], "5");
    let wav = std::fs::read(&files[version.master.as_deref().unwrap()]).unwrap();
    assert!(wav.starts_with(b"RIFF") && wav.len() > 44);
}
