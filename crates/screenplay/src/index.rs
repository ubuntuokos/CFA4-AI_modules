// SPDX-License-Identifier: GPL-3.0-or-later
//! Who speaks and where the scenes play, read from the script (plan 29.2 Character and World).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{Document, ElementKind, Result, SceneCard};

/// Heading prefixes, longest first so that `INT./EXT.` is not read as `INT.`.
const PREFIXES: [&str; 6] = ["INT./EXT", "INT/EXT", "I/E", "INT", "EXT", "EST"];

/// One character or location and the scenes it is in, in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub name: String,
    pub scenes: Vec<String>,
}

/// One scene of the script, in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SceneRow {
    pub id: String,
    pub heading: String,
    pub location: String,
    /// What follows the last ` - ` of the heading (`NIGHT`), or empty.
    pub time: String,
    pub characters: Vec<String>,
    pub card: SceneCard,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Index {
    pub scenes: Vec<SceneRow>,
    pub characters: Vec<Entry>,
    pub locations: Vec<Entry>,
}

/// `ANNA (V.O.)` and `Anna^` are the character `ANNA`.
fn character(cue: &str) -> String {
    let name = cue.split('(').next().unwrap_or("").trim().trim_end_matches('^').trim_end();
    name.to_uppercase()
}

/// `INT. KITCHEN - NIGHT` is the location `KITCHEN`.
fn location(heading: &str) -> String {
    let mut place = heading.trim();
    for prefix in PREFIXES {
        let rest = place.get(prefix.len()..).filter(|_| place.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix)));
        if let Some(rest) = rest.filter(|r| r.starts_with(['.', ' '])) {
            place = rest.trim_start_matches(['.', ' ']);
            break;
        }
    }
    let place = place.rsplit_once(" - ").map_or(place, |(place, _time)| place);
    place.trim().to_uppercase()
}

/// `INT. KITCHEN - NIGHT` as (`INT`, `KITCHEN`, `NIGHT`).
pub(crate) fn heading_parts(heading: &str) -> (String, String, String) {
    let text = heading.trim();
    let interior = PREFIXES
        .into_iter()
        .find(|prefix| {
            text.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
                && text.get(prefix.len()..).is_some_and(|rest| rest.starts_with(['.', ' ']))
        })
        .unwrap_or("");
    let time = heading.rsplit_once(" - ").map_or(String::new(), |(_, time)| time.trim().to_uppercase());
    (interior.to_owned(), location(heading), time)
}

fn add(entries: &mut BTreeMap<String, Vec<String>>, name: String, scene: Option<&str>) {
    if name.is_empty() {
        return;
    }
    let scenes = entries.entry(name).or_default();
    if let Some(scene) = scene
        && scenes.last().is_none_or(|last| last != scene)
    {
        scenes.push(scene.to_owned());
    }
}

/// Characters and locations, each list sorted by name.
pub fn index(doc: &Document) -> Result<Index> {
    doc.validate()?;
    let mut characters = BTreeMap::new();
    let mut locations = BTreeMap::new();
    let scenes = doc.scenes.iter().map(|s| (Some(s.id.as_str()), s.elements.as_slice()));
    for (scene, elements) in std::iter::once((None, doc.preamble.as_slice())).chain(scenes) {
        for element in elements.iter().filter(|e| e.kind == ElementKind::Character) {
            add(&mut characters, character(&element.text), scene);
        }
    }
    let mut rows = Vec::with_capacity(doc.scenes.len());
    for scene in &doc.scenes {
        let place = location(&scene.heading);
        add(&mut locations, place.clone(), Some(&scene.id));
        let mut speakers: Vec<String> = Vec::new();
        for element in scene.elements.iter().filter(|e| e.kind == ElementKind::Character) {
            let name = character(&element.text);
            if !name.is_empty() && !speakers.contains(&name) {
                speakers.push(name);
            }
        }
        rows.push(SceneRow {
            id: scene.id.clone(),
            heading: scene.heading.clone(),
            location: place,
            time: heading_parts(&scene.heading).2,
            characters: speakers,
            card: scene.card.clone(),
        });
    }
    let entries = |map: BTreeMap<String, Vec<String>>| map.into_iter().map(|(name, scenes)| Entry { name, scenes }).collect();
    Ok(Index { scenes: rows, characters: entries(characters), locations: entries(locations) })
}

/// The document with one scene moved `by` places (negative: earlier). Ids do not change; a move
/// past either end stops there.
pub fn move_scene(doc: &Document, scene_id: &str, by: i32) -> Result<Document> {
    doc.validate()?;
    let from = doc.scenes.iter().position(|s| s.id == scene_id).ok_or_else(|| crate::model::invalid(format!("unknown scene: {scene_id}")))?;
    let step = usize::try_from(by.unsigned_abs()).unwrap_or(usize::MAX);
    let to = if by < 0 { from.saturating_sub(step) } else { from.saturating_add(step).min(doc.scenes.len().saturating_sub(1)) };
    let mut moved = doc.clone();
    let scene = moved.scenes.remove(from);
    moved.scenes.insert(to, scene);
    moved.validate()?;
    Ok(moved)
}
