// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 the CFA4 contributors

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use cfa4_music_compose::*;
use cfa4_time::Tick;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn version(asset: &str) -> MusicVersion {
    MusicVersion {
        id: 0,
        parent: None,
        label: "első".into(),
        tempo_milli_bpm: 120_000,
        key: "d-moll".into(),
        lyrics: "Árvíztűrő".into(),
        sections: vec![Section { kind: SectionKind::Verse, start: Tick(0), duration: Tick(1000) }],
        tracks: vec![Track {
            name: "Vonósok".into(),
            instrument: "strings".into(),
            clips: vec![Clip { asset: asset.into(), start: Tick(0), duration: Tick(1000), source_in: Tick(0) }],
            gain_mb: -300,
            pan_milli: 0,
            muted: false,
            effects: vec![],
        }],
        mix_effects: vec![],
        target_loudness_milli_lufs: Some(-23_000),
        master: Some(asset.into()),
        generation: Some(Generation { prompt: "lassú".into(), model_id: "m".into(), model_version: "1".into(), seed: u64::MAX, params: BTreeMap::new() }),
    }
}

fn sample(dir: &Path) -> (MusicProject, BTreeMap<String, PathBuf>) {
    let data = b"RIFF test audio";
    let source = dir.join("a.wav");
    fs::write(&source, data).unwrap();
    let mut project = MusicProject::new("p1", "Próba", StartMode::Instrumental).unwrap();
    project.add_asset(Asset { sha256: hex(data), kind: AssetKind::Audio, bytes: data.len() as u64, name: "../../a.wav".into() }).unwrap();
    project.add_version(version(&hex(data))).unwrap();
    (project, BTreeMap::from([(hex(data), source)]))
}

#[test]
fn save_and_restore_without_a_video_project() {
    let dir = tempfile::tempdir().unwrap();
    let (project, sources) = sample(dir.path());
    let package = dir.path().join("p.cfamusic");
    save(&package, &project, &sources).unwrap();
    let (restored, files) = open(&package, &dir.path().join("out")).unwrap();
    assert_eq!(restored, project);
    let (hash, file) = files.iter().next().unwrap();
    assert_eq!(&hex(&fs::read(file).unwrap()), hash);
}

#[test]
fn a_new_version_never_overwrites_an_older_one() {
    let dir = tempfile::tempdir().unwrap();
    let (mut project, sources) = sample(dir.path());
    let first = project.current().unwrap().clone();
    let asset = sources.keys().next().unwrap();
    let second = project.add_version(version(asset)).unwrap();
    project.select_version(first.id).unwrap();
    let third = project.add_version(version(asset)).unwrap();
    assert_eq!((second, third), (2, 3));
    assert_eq!(project.version(3).unwrap().parent, Some(1));
    assert_eq!(project.version(1), Some(&first));
    assert!(project.select_version(9).is_err());
    project.validate().unwrap();
}

#[test]
fn invalid_values_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (mut project, sources) = sample(dir.path());
    let asset = sources.keys().next().unwrap();
    let mut v = version(asset);
    v.tracks[0].clips[0].start = Tick(i64::MAX);
    assert!(project.add_version(v).is_err());
    assert!(project.add_version(version(&"0".repeat(64))).is_err());
    assert!(project.add_asset(Asset { sha256: "../x".into(), kind: AssetKind::Stem, bytes: 1, name: String::new() }).is_err());
    assert_eq!(project.versions().len(), 1);
}

#[test]
fn a_changed_source_keeps_the_previous_package() {
    let dir = tempfile::tempdir().unwrap();
    let (project, sources) = sample(dir.path());
    let package = dir.path().join("p.cfamusic");
    save(&package, &project, &sources).unwrap();
    let before = fs::read(&package).unwrap();
    fs::write(sources.values().next().unwrap(), b"something else").unwrap();
    assert!(save(&package, &project, &sources).is_err());
    assert_eq!(fs::read(&package).unwrap(), before);
}

fn zip_of(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(fs::File::create(path).unwrap());
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, data) in entries {
        zip.start_file(*name, stored).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn hostile_packages_leave_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let (project, sources) = sample(dir.path());
    let manifest = serde_json::to_vec(&project).unwrap();
    let asset = format!("assets/{}", sources.keys().next().unwrap());
    let good = b"RIFF test audio".as_slice();
    let cases: &[&[(&str, &[u8])]] = &[
        &[],
        &[("manifest.json", b"not json")],
        &[("manifest.json", &manifest)],
        &[("manifest.json", &manifest), (&asset, b"RIFF test audiX")],
        &[("manifest.json", &manifest), (&asset, b"short")],
        &[("manifest.json", &manifest), ("../escape", good)],
        &[("manifest.json", &manifest), (&asset, good), ("extra", good)],
    ];
    let package = dir.path().join("bad.cfamusic");
    let out = dir.path().join("out");
    for entries in cases {
        zip_of(&package, entries);
        assert!(open(&package, &out).is_err());
        assert!(!out.exists());
    }
    fs::write(&package, b"not a zip at all").unwrap();
    assert!(open(&package, &out).is_err());
    let left: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left.len(), 2, "only the source and the bad package: {left:?}");
}

#[test]
fn limits_and_existing_target_are_respected() {
    let dir = tempfile::tempdir().unwrap();
    let (project, sources) = sample(dir.path());
    let package = dir.path().join("p.cfamusic");
    let small = Limits { asset_bytes: 3, ..Limits::default() };
    assert!(save_with(&package, &project, &sources, small).is_err());
    save(&package, &project, &sources).unwrap();
    assert!(open_with(&package, &dir.path().join("out"), small).is_err());
    assert!(open(&package, dir.path()).is_err());
}
