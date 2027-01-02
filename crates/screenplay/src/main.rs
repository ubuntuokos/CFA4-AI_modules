// SPDX-License-Identifier: GPL-3.0-or-later
//! `cfa4-screenplay`: the process boundary of the screenplay crate for the Qt6 studio panel
//! (ADR 0025 point 3). One command per run: input on stdin, one JSON object on stdout.
//!
//! ```text
//! cfa4-screenplay new    --story-id ID [--profile PROFILE] [--language TAG]
//! cfa4-screenplay import --format fountain|fdx [--story-id ID] [--profile PROFILE] [--allow-loss]
//! cfa4-screenplay export --format fountain|fdx|text [--allow-loss] (stdin: CFA4 JSON)
//! cfa4-screenplay check                                            (stdin: CFA4 JSON)
//! cfa4-screenplay index                                            (stdin: CFA4 JSON)
//! cfa4-screenplay move-scene --scene-id ID --by N   (stdin: CFA4 JSON)
//! cfa4-screenplay number-scenes                                    (stdin: CFA4 JSON)
//! cfa4-screenplay scene-card --scene-id ID   (stdin: {"base": CFA4 JSON, "card": {...}})
//! cfa4-screenplay shots --scene-id ID   (stdin: {"base": CFA4 JSON, "shots": [...]})
//! cfa4-screenplay filmdsl-export                                   (stdin: CFA4 JSON)
//! cfa4-screenplay filmdsl-import [--allow-loss]  (stdin: {"base": CFA4 JSON, "filmdsl": "...", "entities": [...]})
//! cfa4-screenplay revise [--allow-loss]     (stdin: {"base": CFA4 JSON, "fountain": "..."})
//! cfa4-screenplay settings [--profile PROFILE] [--language TAG]   (stdin: CFA4 JSON)
//! cfa4-screenplay develop   (stdin: {"base": CFA4 JSON, "development": {...}})
//! cfa4-screenplay fork   --branch-id NAME                          (stdin: CFA4 JSON)
//! ```
//!
//! Success: `{"ok":true,...}`, exit 0. Failure: `{"ok":false,"error":{"code","message","losses"}}`,
//! exit 1 (2 for wrong arguments). `contentHash` is what `story.revision.save` expects.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing))]

use serde::Deserialize;
use std::io::{Read, Write};
use std::process::ExitCode;

use cfa4_screenplay::development::{self, Development};
use cfa4_screenplay::filmdsl;
use cfa4_screenplay::{Document, Error, MAX_JSON_BYTES, Profile, SceneCard, Shot, edit, fdx, fountain, index, json, shots, text};
use serde_json::{Value, json as object};

#[derive(Default)]
struct Args {
    command: String,
    format: Option<String>,
    story_id: Option<String>,
    branch_id: Option<String>,
    profile: Option<Profile>,
    language: Option<String>,
    scene_id: Option<String>,
    by: Option<i32>,
    allow_loss: bool,
}

fn parse_args(mut raw: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args {
        command: raw
            .next()
            .ok_or("missing command: new, import, export, check, index, move-scene, number-scenes, scene-card, revise, settings, develop or fork")?,
        ..Args::default()
    };
    while let Some(flag) = raw.next() {
        let mut value = || raw.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--format" => args.format = Some(value()?),
            "--story-id" => args.story_id = Some(value()?),
            "--branch-id" => args.branch_id = Some(value()?),
            "--profile" => {
                let name = value()?;
                args.profile = Some(serde_json::from_value(Value::String(name.clone())).map_err(|_| format!("unknown profile: {name}"))?);
            }
            "--language" => args.language = Some(value()?),
            "--scene-id" => args.scene_id = Some(value()?),
            "--by" => args.by = Some(value()?.parse().map_err(|_| "--by needs a whole number".to_owned())?),
            "--allow-loss" => args.allow_loss = true,
            _ => return Err(format!("unknown argument: {flag}")),
        }
    }
    Ok(args)
}

enum Failure {
    Usage(String),
    Screenplay(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Screenplay(error)
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Revise {
    base: Value,
    fountain: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Card {
    base: Value,
    card: SceneCard,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shots {
    base: Value,
    shots: Vec<Shot>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FilmImport {
    base: Value,
    /// FilmDSL JSON text.
    filmdsl: String,
    /// The story's character, location and prop ids.
    #[serde(default)]
    entities: std::collections::HashSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Develop {
    base: Value,
    development: Development,
}

fn document_reply(doc: &Document) -> Result<Value, Failure> {
    Ok(object!({"ok": true, "document": doc, "contentHash": doc.digest()?}))
}

fn run(args: &Args, input: &str) -> Result<Value, Failure> {
    let usage = |message: &str| Failure::Usage(message.to_owned());
    match args.command.as_str() {
        "new" => {
            let story_id = args.story_id.as_deref().ok_or_else(|| usage("new needs --story-id"))?;
            let mut doc = Document::new(story_id, args.profile.unwrap_or_default())?;
            doc.language = args.language.clone().unwrap_or_default();
            doc.validate()?;
            document_reply(&doc)
        }
        "check" => document_reply(&json::from_str(input)?),
        "import" => {
            let import = match args.format.as_deref() {
                Some("fountain") => fountain::import,
                Some("fdx") => fdx::import,
                _ => return Err(usage("import needs --format fountain or fdx")),
            };
            let (mut doc, receipt) = import(input, args.profile.unwrap_or_default(), args.allow_loss)?;
            // The derived story id repeats for identical scripts; a project supplies its own.
            if let Some(story_id) = &args.story_id {
                doc.story_id.clone_from(story_id);
            }
            doc.language = args.language.clone().unwrap_or_default();
            doc.validate()?;
            let mut reply = document_reply(&doc)?;
            if let Some(map) = reply.as_object_mut() {
                map.insert("receipt".to_owned(), object!(receipt));
            }
            Ok(reply)
        }
        "export" => {
            let export = match args.format.as_deref() {
                Some("fountain") => fountain::export,
                Some("fdx") => fdx::export,
                Some("text") => text::export,
                _ => return Err(usage("export needs --format fountain, fdx or text")),
            };
            let (text, receipt) = export(&json::from_str(input)?, args.allow_loss)?;
            Ok(object!({"ok": true, "text": text, "receipt": receipt}))
        }
        "move-scene" => {
            let scene = args.scene_id.as_deref().ok_or_else(|| usage("move-scene needs --scene-id"))?;
            let by = args.by.ok_or_else(|| usage("move-scene needs --by"))?;
            document_reply(&index::move_scene(&json::from_str(input)?, scene, by)?)
        }
        "number-scenes" => document_reply(&edit::number_scenes(&json::from_str(input)?)?),
        "scene-card" => {
            let scene = args.scene_id.as_deref().ok_or_else(|| usage("scene-card needs --scene-id"))?;
            let request: Card = serde_json::from_str(input).map_err(|e| Error::Invalid(format!("invalid scene-card request: {e}")))?;
            let base = json::from_str(&request.base.to_string())?;
            document_reply(&edit::set_card(&base, scene, request.card)?)
        }
        "shots" => {
            let scene = args.scene_id.as_deref().ok_or_else(|| usage("shots needs --scene-id"))?;
            let request: Shots = serde_json::from_str(input).map_err(|e| Error::Invalid(format!("invalid shots request: {e}")))?;
            let base = json::from_str(&request.base.to_string())?;
            document_reply(&shots::set_shots(&base, scene, request.shots)?)
        }
        "filmdsl-export" => {
            let film = filmdsl::export(&json::from_str(input)?)?;
            Ok(object!({"ok": true, "text": filmdsl::to_string(&film)?, "yaml": filmdsl::to_yaml(&film)?}))
        }
        "filmdsl-import" => {
            let request: FilmImport = serde_json::from_str(input).map_err(|e| Error::Invalid(format!("invalid filmdsl-import request: {e}")))?;
            let base = json::from_str(&request.base.to_string())?;
            let (doc, losses) = filmdsl::import(&base, &filmdsl::from_str(&request.filmdsl)?, &request.entities, args.allow_loss)?;
            let mut reply = document_reply(&doc)?;
            if let Some(reply) = reply.as_object_mut() {
                reply.insert("losses".to_owned(), object!(losses));
            }
            Ok(reply)
        }
        "index" => {
            let found = index::index(&json::from_str(input)?)?;
            Ok(object!({"ok": true, "scenes": found.scenes, "characters": found.characters, "locations": found.locations}))
        }
        "revise" => {
            let request: Revise = serde_json::from_str(input).map_err(|e| Error::Invalid(format!("invalid revise request: {e}")))?;
            let base = json::from_str(&request.base.to_string())?;
            let (text, receipt) = fountain::import(&request.fountain, base.profile, args.allow_loss)?;
            let mut reply = document_reply(&edit::revise(&base, &text)?)?;
            if let Some(map) = reply.as_object_mut() {
                map.insert("receipt".to_owned(), object!(receipt));
            }
            Ok(reply)
        }
        "settings" => document_reply(&edit::settings(&json::from_str(input)?, args.profile, args.language.as_deref())?),
        "develop" => {
            let request: Develop = serde_json::from_str(input).map_err(|e| Error::Invalid(format!("invalid develop request: {e}")))?;
            let base = json::from_str(&request.base.to_string())?;
            document_reply(&development::set(&base, request.development)?)
        }
        "fork" => {
            let branch = args.branch_id.as_deref().ok_or_else(|| usage("fork needs --branch-id"))?;
            document_reply(&edit::fork_branch(&json::from_str(input)?, branch)?)
        }
        other => Err(Failure::Usage(format!("unknown command: {other}"))),
    }
}

fn failure_reply(failure: &Failure) -> (Value, u8) {
    let (code, message, losses, exit) = match failure {
        Failure::Usage(message) => ("USAGE", message.clone(), None, 2),
        Failure::Screenplay(error @ Error::Invalid(_)) => ("INVALID", error.to_string(), None, 1),
        Failure::Screenplay(error @ Error::Limit(_)) => ("LIMIT", error.to_string(), None, 1),
        Failure::Screenplay(error @ Error::Fidelity { losses, .. }) => ("FIDELITY", error.to_string(), Some(losses), 1),
    };
    (object!({"ok": false, "error": {"code": code, "message": message, "losses": losses}}), exit)
}

/// Reads at most one byte more than the largest accepted input.
fn read_input(source: impl Read) -> Result<String, Failure> {
    let mut input = String::new();
    let cap = u64::try_from(MAX_JSON_BYTES).unwrap_or(u64::MAX).saturating_add(1);
    source.take(cap).read_to_string(&mut input).map_err(|e| Failure::Screenplay(Error::Invalid(format!("unreadable input (UTF-8 expected): {e}"))))?;
    if input.len() > MAX_JSON_BYTES {
        return Err(Error::Limit("input larger than 32 MiB").into());
    }
    Ok(input)
}

fn main() -> ExitCode {
    let result = parse_args(std::env::args().skip(1)).map_err(Failure::Usage).and_then(|args| {
        let input = if args.command == "new" { String::new() } else { read_input(std::io::stdin().lock())? };
        run(&args, &input)
    });
    let (reply, exit) = match result {
        Ok(reply) => (reply, 0),
        Err(failure) => failure_reply(&failure),
    };
    if writeln!(std::io::stdout().lock(), "{reply}").is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(exit)
}
