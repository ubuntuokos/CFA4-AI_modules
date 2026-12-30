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

#[test]
fn imported_audio_is_exported_as_wav_and_flac_with_the_same_samples() {
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("song.cfamusic");
    run(&["new", "--id", "p", "--title", "T", "--start-mode", "imported_recording", text(&package)], "");
    // 16 bit mono 8 kHz, three samples.
    let mut wav = b"RIFF\x2a\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x06\0\0\0".to_vec();
    wav.extend_from_slice(&[0x00, 0x40, 0x00, 0xc0, 0x01, 0x00]);
    let source = dir.path().join("take.wav");
    std::fs::write(&source, &wav).unwrap();
    let (_, reply) = run(&["import", "--kind", "audio", text(&package), text(&source)], "");
    let asset = reply["project"]["assets"][0]["sha256"].as_str().unwrap().to_owned();

    for format in ["wav", "flac"] {
        let out = dir.path().join(format!("out.{format}"));
        let (code, reply) = run(&["export", "--asset", &asset, "--format", format, text(&package), text(&out)], "");
        assert_eq!(code, Some(0), "{reply}");
        // Importing the export again and converting it back gives the same WAV.
        let (_, reply) = run(&["import", "--kind", "audio", text(&package), text(&out)], "");
        let again = reply["project"]["assets"].as_array().unwrap().last().unwrap()["sha256"].as_str().unwrap().to_owned();
        let back = dir.path().join("back.wav");
        assert_eq!(run(&["export", "--asset", &again, "--format", "wav", text(&package), text(&back)], "").0, Some(0));
        let back = std::fs::read(&back).unwrap();
        // 24 bit data after the 44 byte header, padded to an even length.
        assert_eq!(&back[44..], &[0, 0, 0x40, 0, 0, 0xc0, 0, 1, 0, 0], "{format}");
    }
    let bad = dir.path().join("x.wav");
    let midi = dir.path().join("t.mid");
    std::fs::write(&midi, b"MThd").unwrap();
    let (_, reply) = run(&["import", "--kind", "midi", text(&package), text(&midi)], "");
    let asset = reply["project"]["assets"].as_array().unwrap().last().unwrap()["sha256"].as_str().unwrap().to_owned();
    assert_eq!(run(&["export", "--asset", &asset, "--format", "wav", text(&package), text(&bad)], "").0, Some(1));
    assert!(!bad.exists());
}

#[test]
fn loudness_of_an_imported_file_is_measured() {
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("l.cfamusic");
    assert_eq!(run(&["new", "--id", "l", "--title", "L", "--start-mode", "vocal_song", text(&package)], "").0, Some(0));
    // Two seconds of a 997 Hz sine at -20 dBFS in both channels: -20 LUFS.
    let samples: Vec<i16> = (0..96_000)
        .flat_map(|i| {
            let v = ((i as f64 * 997.0 / 48_000.0 * std::f64::consts::TAU).sin() * 3276.8).round() as i16;
            [v, v]
        })
        .collect();
    let data = (samples.len() * 2) as u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&192_000u32.to_le_bytes());
    wav.extend_from_slice(b"\x04\0\x10\0data");
    wav.extend_from_slice(&data.to_le_bytes());
    wav.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    let tone = dir.path().join("tone.wav");
    std::fs::write(&tone, wav).unwrap();
    let (_, reply) = run(&["import", "--kind", "audio", text(&package), text(&tone)], "");
    let asset = reply["project"]["assets"][0]["sha256"].as_str().unwrap().to_owned();
    let before = std::fs::read(&package).unwrap();

    let (code, reply) = run(&["loudness", "--asset", &asset, text(&package)], "");
    assert_eq!(code, Some(0), "{reply}");
    let lufs = reply["loudness"]["integratedLufs"].as_f64().unwrap();
    assert!((lufs + 20.0).abs() < 0.2, "{lufs}");
    assert!((reply["loudness"]["truePeakDbtp"].as_f64().unwrap() + 20.0).abs() < 0.2);
    // Two seconds are too short for a loudness range.
    assert!(reply["loudness"]["loudnessRangeLu"].is_null(), "{reply}");
    assert_eq!(std::fs::read(&package).unwrap(), before);
    assert_eq!(run(&["loudness", "--asset", "0000", text(&package)], "").0, Some(1));
}
