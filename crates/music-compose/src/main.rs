// SPDX-License-Identifier: GPL-3.0-or-later
//! `cfa4-music-compose`: the process boundary of the Music Studio panel (editor ADR 0025 point 3).
//! One command per run on a `.cfamusic` package; one JSON object on stdout.
//!
//! ```text
//! cfa4-music-compose new    --id ID --title T --start-mode MODE [--replace] PACKAGE
//! cfa4-music-compose info   PACKAGE
//! cfa4-music-compose edit   PACKAGE   (stdin: {"label","tempoMilliBpm","key","lyrics"})
//! cfa4-music-compose select --version N PACKAGE
//! cfa4-music-compose import --kind audio|stem|midi|music_xml|abc PACKAGE SOURCE
//! cfa4-music-compose export --asset SHA256 [--format wav|flac] PACKAGE OUTPUT
//! cfa4-music-compose loudness --asset SHA256 PACKAGE
//! ```
//!
//! `export` without `--format` copies the stored file unchanged; with it, the audio is decoded and
//! written as 24 bit WAV or FLAC at its own sample rate.
//! `loudness` adds `"loudness":{"integratedLufs","truePeakDbtp","loudnessRangeLu"}` to the reply.
//! `edit` adds a version that keeps the current tracks and sections; no version is rewritten.
//! Success: `{"ok":true,"project":{...}}`, exit 0. Failure: `{"ok":false,"error":{"code","message"}}`,
//! exit 1 (2 for wrong arguments).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing))]

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod convert;

use cfa4_music_compose::{Asset, AssetKind, Limits, MusicError, MusicProject, MusicVersion, StartMode, open, save};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MAX_INPUT: u64 = 1024 * 1024;

enum Failure {
    Usage(String),
    Music(MusicError),
}

impl<E: Into<MusicError>> From<E> for Failure {
    fn from(error: E) -> Self {
        Self::Music(error.into())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Edit {
    label: String,
    tempo_milli_bpm: u32,
    key: String,
    lyrics: String,
}

#[derive(Default)]
struct Args {
    command: String,
    flags: BTreeMap<String, String>,
    replace: bool,
    paths: Vec<PathBuf>,
}

fn parse_args(mut raw: impl Iterator<Item = String>) -> Result<Args, Failure> {
    let mut args =
        Args { command: raw.next().ok_or_else(|| usage("missing command: new, info, edit, select, import, export or loudness"))?, ..Args::default() };
    while let Some(arg) = raw.next() {
        match arg.as_str() {
            "--replace" => args.replace = true,
            "--id" | "--title" | "--start-mode" | "--version" | "--kind" | "--asset" | "--format" => {
                let value = raw.next().ok_or_else(|| usage(&format!("{arg} needs a value")))?;
                args.flags.insert(arg, value);
            }
            _ if arg.starts_with("--") => return Err(usage(&format!("unknown argument: {arg}"))),
            _ => args.paths.push(arg.into()),
        }
    }
    Ok(args)
}

fn usage(message: &str) -> Failure {
    Failure::Usage(message.to_owned())
}

impl Args {
    fn flag(&self, name: &str) -> Result<&str, Failure> {
        self.flags.get(name).map(String::as_str).ok_or_else(|| usage(&format!("{} needs {name}", self.command)))
    }

    /// A flag whose value is one of an enum's snake_case names.
    fn named<T: DeserializeOwned>(&self, name: &str) -> Result<T, Failure> {
        let value = self.flag(name)?;
        serde_json::from_value(Value::String(value.to_owned())).map_err(|_| usage(&format!("unknown {name}: {value}")))
    }

    fn path(&self, index: usize) -> Result<&Path, Failure> {
        self.paths.get(index).map(PathBuf::as_path).ok_or_else(|| usage(&format!("{} needs a file", self.command)))
    }
}

/// Hash and size of a file, bounded by the package's asset limit.
fn digest(source: &Path) -> Result<(String, u64), Failure> {
    if !source.metadata()?.is_file() {
        return Err(MusicError::Invalid("not a regular file".into()).into());
    }
    let limit = Limits::default().asset_bytes;
    let mut hasher = Sha256::new();
    let mut reader = File::open(source)?.take(limit.saturating_add(1));
    let mut buffer = vec![0; 64 * 1024];
    let mut bytes = 0u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(buffer.get(..read).unwrap_or_default());
        bytes = bytes.saturating_add(read as u64);
    }
    if bytes > limit {
        return Err(MusicError::Limit("asset size").into());
    }
    Ok((hasher.finalize().iter().map(|b| format!("{b:02x}")).collect(), bytes))
}

/// The current version with new data, or the first version of an empty project.
fn edited(project: &MusicProject, edit: Edit) -> MusicVersion {
    let mut version = project.current().cloned().unwrap_or(MusicVersion {
        id: 0,
        parent: None,
        label: String::new(),
        tempo_milli_bpm: 0,
        key: String::new(),
        lyrics: String::new(),
        sections: Vec::new(),
        tracks: Vec::new(),
        mix_effects: Vec::new(),
        target_loudness_milli_lufs: None,
        master: None,
        generation: None,
    });
    version.label = edit.label;
    version.tempo_milli_bpm = edit.tempo_milli_bpm;
    version.key = edit.key;
    version.lyrics = edit.lyrics;
    // A hand edit was not generated.
    version.generation = None;
    version
}

fn run(args: &Args, input: impl Read) -> Result<(MusicProject, Option<Value>), Failure> {
    if args.command == "new" {
        let dest = args.path(0)?;
        if !args.replace && dest.try_exists()? {
            return Err(MusicError::Package("the file already exists".into()).into());
        }
        let project = MusicProject::new(args.flag("--id")?, args.flag("--title")?, args.named::<StartMode>("--start-mode")?)?;
        save(dest, &project, &BTreeMap::new())?;
        return Ok((project, None));
    }
    let package = args.path(0)?;
    // Assets are unpacked for this run only, beside nothing of the user's.
    let scratch = tempfile::tempdir()?;
    let (mut project, mut files) = open(package, &scratch.path().join("assets"))?;
    match args.command.as_str() {
        "info" => return Ok((project, None)),
        "loudness" => {
            let asset = args.flag("--asset")?;
            let source = files.get(asset).ok_or_else(|| MusicError::Invalid("unknown asset".into()))?;
            let name = project.assets().iter().find(|a| a.sha256 == asset).map(|a| a.name.as_str()).unwrap_or_default();
            let measured = convert::loudness(source, name)?;
            return Ok((project, Some(measured)));
        }
        "edit" => {
            let mut text = String::new();
            input.take(MAX_INPUT).read_to_string(&mut text)?;
            let version = edited(&project, serde_json::from_str(&text)?);
            project.add_version(version)?;
        }
        "select" => project.select_version(args.flag("--version")?.parse().map_err(|_| usage("--version needs a number"))?)?,
        "import" => {
            let source = args.path(1)?;
            let (sha256, bytes) = digest(source)?;
            let name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            project.add_asset(Asset { sha256: sha256.clone(), kind: args.named::<AssetKind>("--kind")?, bytes, name })?;
            files.insert(sha256, source.to_owned());
        }
        "export" => {
            let output = args.path(1)?;
            let asset = args.flag("--asset")?;
            let source = files.get(asset).ok_or_else(|| MusicError::Invalid("unknown asset".into()))?;
            // Written beside the destination first, so a failure keeps the old file.
            let dir = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            if args.flags.contains_key("--format") {
                let name = project.assets().iter().find(|a| a.sha256 == asset).map(|a| a.name.as_str()).unwrap_or_default();
                convert::convert(source, name, args.named("--format")?, tmp.as_file_mut())?;
            } else {
                std::io::copy(&mut File::open(source)?, tmp.as_file_mut())?;
            }
            tmp.as_file().sync_all()?;
            tmp.persist(output).map_err(|e| MusicError::Io(e.error))?;
            return Ok((project, None));
        }
        other => return Err(usage(&format!("unknown command: {other}"))),
    }
    save(package, &project, &files)?;
    Ok((project, None))
}

fn main() -> ExitCode {
    let result = parse_args(std::env::args().skip(1)).and_then(|args| run(&args, std::io::stdin().lock()));
    let (reply, exit) = match result {
        Ok((project, None)) => (json!({"ok": true, "project": project}), 0),
        Ok((project, Some(loudness))) => (json!({"ok": true, "project": project, "loudness": loudness}), 0),
        Err(failure) => {
            let (code, message, exit) = match failure {
                Failure::Usage(message) => ("USAGE", message, 2),
                Failure::Music(error @ MusicError::Limit(_)) => ("LIMIT", error.to_string(), 1),
                Failure::Music(error @ MusicError::Io(_)) => ("IO", error.to_string(), 1),
                Failure::Music(error) => ("INVALID", error.to_string(), 1),
            };
            (json!({"ok": false, "error": {"code": code, "message": message}}), exit)
        }
    };
    if writeln!(std::io::stdout().lock(), "{reply}").is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(exit)
}
