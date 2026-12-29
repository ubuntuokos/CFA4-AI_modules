// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 the CFA4 contributors

//! The music project: versions are only ever added, never rewritten (MC-06).

use std::collections::{BTreeMap, BTreeSet};

use cfa4_time::Tick;
use serde::{Deserialize, Serialize};

use crate::MusicError;

/// Version of the manifest schema this code writes and reads.
pub const SCHEMA: &str = "cfa4.music-project/v1";
const MAX_NAME: usize = 512;
const MAX_TEXT: usize = 64 * 1024;
const MAX_LIST: usize = 10_000;

/// How the project was started (MU 2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartMode {
    NewComposition,
    Instrumental,
    VocalSong,
    LyricsAndMusic,
    Continuation,
    Rework,
    ImportedRecording,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    /// Audio of a track or the lossless master.
    Audio,
    Stem,
    Midi,
    MusicXml,
    Abc,
}

/// A file of the project, named by its content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    /// Lowercase hex SHA-256 of the content.
    pub sha256: String,
    pub kind: AssetKind,
    pub bytes: u64,
    /// Display name only; never used as a path.
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    Intro,
    Verse,
    Chorus,
    Bridge,
    Outro,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub kind: SectionKind,
    pub start: Tick,
    pub duration: Tick,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    pub name: String,
    pub params: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    /// SHA-256 of an asset of the project.
    pub asset: String,
    pub start: Tick,
    pub duration: Tick,
    /// Offset into the asset.
    pub source_in: Tick,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub name: String,
    pub instrument: String,
    pub clips: Vec<Clip>,
    /// Gain in millibels (1/100 dB).
    pub gain_mb: i32,
    /// -1000 (left) … 1000 (right).
    pub pan_milli: i32,
    pub muted: bool,
    pub effects: Vec<Effect>,
}

/// How a generated version was made. Recorded as data; this crate runs no model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Generation {
    pub prompt: String,
    pub model_id: String,
    pub model_version: String,
    pub seed: u64,
    pub params: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MusicVersion {
    /// Unique in the project, starting at 1.
    pub id: u32,
    pub parent: Option<u32>,
    pub label: String,
    pub tempo_milli_bpm: u32,
    pub key: String,
    pub lyrics: String,
    pub sections: Vec<Section>,
    pub tracks: Vec<Track>,
    pub mix_effects: Vec<Effect>,
    /// Mastering loudness target in 1/1000 LUFS, if one was chosen.
    pub target_loudness_milli_lufs: Option<i32>,
    /// SHA-256 of the lossless master, if rendered.
    pub master: Option<String>,
    pub generation: Option<Generation>,
}

/// A standalone music project. It never depends on a video project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MusicProject {
    schema: String,
    pub id: String,
    pub title: String,
    pub start_mode: StartMode,
    assets: Vec<Asset>,
    versions: Vec<MusicVersion>,
    current: Option<u32>,
}

fn check(ok: bool, what: &str) -> Result<(), MusicError> {
    if ok { Ok(()) } else { Err(MusicError::Invalid(what.to_string())) }
}

/// True for 64 lowercase hex digits.
pub(crate) fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn effects_ok(effects: &[Effect]) -> bool {
    effects.len() <= MAX_LIST
        && effects
            .iter()
            .all(|e| e.name.len() <= MAX_NAME && e.params.len() <= MAX_LIST && e.params.iter().all(|(k, v)| k.len() <= MAX_NAME && v.len() <= MAX_TEXT))
}

fn span_ok(start: Tick, duration: Tick) -> bool {
    start.0 >= 0 && duration.0 > 0 && start.0.checked_add(duration.0).is_some_and(|end| end <= Tick::MAX.0)
}

impl MusicProject {
    pub fn new(id: &str, title: &str, start_mode: StartMode) -> Result<Self, MusicError> {
        let project = Self {
            schema: SCHEMA.to_string(),
            id: id.to_string(),
            title: title.to_string(),
            start_mode,
            assets: Vec::new(),
            versions: Vec::new(),
            current: None,
        };
        project.validate()?;
        Ok(project)
    }

    pub fn assets(&self) -> &[Asset] {
        &self.assets
    }

    pub fn versions(&self) -> &[MusicVersion] {
        &self.versions
    }

    pub fn current(&self) -> Option<&MusicVersion> {
        self.current.and_then(|id| self.version(id))
    }

    pub fn version(&self, id: u32) -> Option<&MusicVersion> {
        self.versions.iter().find(|v| v.id == id)
    }

    /// Registers an asset. The same content registered twice stays one asset.
    pub fn add_asset(&mut self, asset: Asset) -> Result<(), MusicError> {
        check(is_sha256(&asset.sha256), "asset hash")?;
        check(asset.name.len() <= MAX_NAME, "asset name")?;
        if let Some(old) = self.assets.iter().find(|a| a.sha256 == asset.sha256) {
            return check(old.bytes == asset.bytes, "same hash with a different size");
        }
        check(self.assets.len() < MAX_LIST, "too many assets")?;
        self.assets.push(asset);
        Ok(())
    }

    /// Adds a new version and makes it current. The given `id` and `parent` are replaced: the new
    /// version gets the next free number and descends from the current one.
    pub fn add_version(&mut self, mut version: MusicVersion) -> Result<u32, MusicError> {
        let last = self.versions.iter().map(|v| v.id).max().unwrap_or(0);
        let id = last.checked_add(1).ok_or(MusicError::Limit("version numbers"))?;
        version.id = id;
        version.parent = self.current;
        check(self.versions.len() < MAX_LIST, "too many versions")?;
        self.check_version(&version, &self.asset_hashes())?;
        self.versions.push(version);
        self.current = Some(id);
        Ok(id)
    }

    /// Goes back (or forward) to an existing version without changing any of them.
    pub fn select_version(&mut self, id: u32) -> Result<(), MusicError> {
        check(self.version(id).is_some(), "unknown version")?;
        self.current = Some(id);
        Ok(())
    }

    fn asset_hashes(&self) -> BTreeSet<&str> {
        self.assets.iter().map(|a| a.sha256.as_str()).collect()
    }

    fn check_version(&self, v: &MusicVersion, assets: &BTreeSet<&str>) -> Result<(), MusicError> {
        check(v.label.len() <= MAX_NAME && v.key.len() <= MAX_NAME && v.lyrics.len() <= MAX_TEXT, "version text")?;
        check((1_000..=1_000_000).contains(&v.tempo_milli_bpm), "tempo")?;
        check(v.sections.len() <= MAX_LIST && v.sections.iter().all(|s| span_ok(s.start, s.duration)), "section range")?;
        check(effects_ok(&v.mix_effects), "mix effects")?;
        check(v.tracks.len() <= MAX_LIST, "too many tracks")?;
        for t in &v.tracks {
            check(t.name.len() <= MAX_NAME && t.instrument.len() <= MAX_NAME && effects_ok(&t.effects), "track")?;
            check((-1000..=1000).contains(&t.pan_milli), "pan")?;
            check(t.clips.len() <= MAX_LIST, "too many clips")?;
            for c in &t.clips {
                check(assets.contains(c.asset.as_str()), "clip refers to a missing asset")?;
                check(span_ok(c.start, c.duration) && c.source_in.0 >= 0, "clip range")?;
            }
        }
        check(v.master.as_deref().is_none_or(|m| assets.contains(m)), "master refers to a missing asset")?;
        if let Some(g) = &v.generation {
            check(g.prompt.len() <= MAX_TEXT && g.model_id.len() <= MAX_NAME && g.model_version.len() <= MAX_NAME, "generation text")?;
            check(g.params.len() <= MAX_LIST && g.params.iter().all(|(k, p)| k.len() <= MAX_NAME && p.len() <= MAX_TEXT), "generation parameters")?;
        }
        Ok(())
    }

    /// Checks a project that came from outside.
    pub fn validate(&self) -> Result<(), MusicError> {
        check(self.schema == SCHEMA, "unknown schema version")?;
        check(!self.id.is_empty() && self.id.len() <= MAX_NAME && self.title.len() <= MAX_NAME, "id or title")?;
        check(self.assets.len() <= MAX_LIST && self.versions.len() <= MAX_LIST, "too many entries")?;
        check(self.assets.iter().all(|a| is_sha256(&a.sha256) && a.name.len() <= MAX_NAME), "asset")?;
        let hashes = self.asset_hashes();
        check(hashes.len() == self.assets.len(), "duplicate asset")?;
        let mut seen = BTreeSet::new();
        for v in &self.versions {
            // A parent is always an earlier entry, so the history has no cycles.
            check(v.parent.is_none_or(|p| seen.contains(&p)), "version parent")?;
            check(v.id > 0 && seen.insert(v.id), "version id")?;
            self.check_version(v, &hashes)?;
        }
        check(self.current.map_or(self.versions.is_empty(), |c| seen.contains(&c)), "current version")
    }
}
