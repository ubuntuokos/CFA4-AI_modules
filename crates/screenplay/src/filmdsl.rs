// SPDX-License-Identifier: GPL-3.0-or-later
//! FilmDSL `cfa4.filmdsl/1` (CFA4-CREATIVE-AI-WORKFLOW-001, 27): a declarative exchange view of
//! the scenes and shots of a screenplay. It is not a second scene format and nothing in it is
//! executed. Import only changes shot lists, checks every reference, and refuses (unless loss is
//! allowed) whatever the screenplay cannot keep. The JSON form is also valid YAML; [`to_yaml`]
//! shows it in block style.

use std::collections::{BTreeMap, HashSet};

use cfa4_time::Tick;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::invalid;
use crate::{Document, Error, Frame, Framing, Loss, MAX_JSON_BYTES, Movement, Result, Shot, index};

pub const SCHEMA: &str = "cfa4.filmdsl/1";
const MAX_SCENES: usize = 10_000;
const MAX_LOSSES: usize = 1_000;

/// Fields this version does not know: kept on a read and write, reported on import.
type Extra = BTreeMap<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilmDsl {
    pub schema: String,
    /// The story id: nothing is read across projects.
    pub project: String,
    /// The revision the view was made from.
    pub revision: u64,
    #[serde(default)]
    pub scenes: Vec<Scene>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub id: String,
    #[serde(default)]
    pub heading: Heading,
    /// Character ids of the scene's shots.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub characters: Vec<String>,
    /// World facts belong to the story store; here they are only carried.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<Value>,
    #[serde(default)]
    pub shots: Vec<DslShot>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Read from the script's heading; informative, never imported.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heading {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub interior: String,
    #[serde(default)]
    pub location: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub time: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DslShot {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// `ECU`, `CU`, `MCU`, `MS`, `MLS`, `LS` or `ELS`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub framing: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_mm: Option<u16>,
    #[serde(default)]
    pub movement: DslMovement,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub characters: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub location: String,
    /// Element ids of the scene.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialogue: Vec<String>,
    /// Asset references; never opened here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<Frame>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DslMovement {
    #[serde(default)]
    pub kind: Movement,
    /// The length of the shot, in ticks (254 016 000 000 per second).
    #[serde(default)]
    pub duration_ticks: Tick,
    #[serde(flatten)]
    pub extra: Extra,
}

const FRAMINGS: [(&str, Framing); 7] = [
    ("ECU", Framing::ExtremeCloseUp),
    ("CU", Framing::CloseUp),
    ("MCU", Framing::MediumCloseUp),
    ("MS", Framing::Medium),
    ("MLS", Framing::MediumLong),
    ("LS", Framing::Long),
    ("ELS", Framing::ExtremeLong),
];

/// The FilmDSL view of `doc`.
pub fn export(doc: &Document) -> Result<FilmDsl> {
    doc.validate()?;
    let scenes = doc
        .scenes
        .iter()
        .map(|scene| {
            let mut characters: Vec<String> = Vec::new();
            for id in scene.shots.iter().flat_map(|s| &s.characters) {
                if !characters.contains(id) {
                    characters.push(id.clone());
                }
            }
            let (interior, location, time) = index::heading_parts(&scene.heading);
            Scene {
                id: scene.id.clone(),
                heading: Heading { interior, location, time, extra: Extra::new() },
                characters,
                facts: Vec::new(),
                shots: scene.shots.iter().map(view).collect(),
                extra: Extra::new(),
            }
        })
        .collect();
    Ok(FilmDsl { schema: SCHEMA.to_owned(), project: doc.story_id.clone(), revision: doc.revision, scenes, extra: Extra::new() })
}

fn view(shot: &Shot) -> DslShot {
    DslShot {
        id: shot.id.clone(),
        name: shot.name.clone(),
        framing: FRAMINGS.iter().find(|(_, f)| Some(*f) == shot.framing).map_or_else(String::new, |(code, _)| (*code).to_owned()),
        lens_mm: shot.lens_mm,
        movement: DslMovement { kind: shot.movement, duration_ticks: shot.duration, extra: Extra::new() },
        notes: shot.notes.clone(),
        characters: shot.characters.clone(),
        location: shot.location.clone(),
        dialogue: shot.dialogue.clone(),
        references: shot.references.clone(),
        frames: shot.frames.clone(),
        extra: Extra::new(),
    }
}

pub fn to_string(film: &FilmDsl) -> Result<String> {
    let out = serde_json::to_string_pretty(film).map_err(|e| invalid(e.to_string()))?;
    if out.len() > MAX_JSON_BYTES {
        return Err(Error::Limit("FilmDSL larger than 32 MiB"));
    }
    Ok(out)
}

/// Read a FilmDSL document: size, nesting (serde_json's limit) and schema version.
pub fn from_str(source: &str) -> Result<FilmDsl> {
    if source.len() > MAX_JSON_BYTES {
        return Err(Error::Limit("FilmDSL larger than 32 MiB"));
    }
    let film: FilmDsl = serde_json::from_str(source).map_err(|e| invalid(format!("invalid FilmDSL: {e}")))?;
    if film.schema != SCHEMA {
        return Err(invalid("unknown FilmDSL schema"));
    }
    if film.scenes.len() > MAX_SCENES {
        return Err(Error::Limit("FilmDSL scenes"));
    }
    Ok(film)
}

#[derive(Default)]
struct Lost(Vec<Loss>);

impl Lost {
    fn add(&mut self, at: &str, reason: &str) {
        if self.0.len() < MAX_LOSSES {
            self.0.push(Loss { at: at.to_owned(), reason: reason.to_owned() });
        }
    }

    fn unknown(&mut self, at: &str, extra: &Extra) {
        for name in extra.keys() {
            self.add(at, &format!("unknown field is not kept: {name}"));
        }
    }
}

/// `doc` with the shot lists of the scenes that `film` names, as one new revision; the other
/// scenes are untouched. `entities` are the character, location and prop ids of the story: a
/// reference to anything else is refused.
pub fn import(doc: &Document, film: &FilmDsl, entities: &HashSet<String>, allow_loss: bool) -> Result<(Document, Vec<Loss>)> {
    doc.validate()?;
    if film.project != doc.story_id {
        return Err(invalid("the FilmDSL belongs to another project"));
    }
    let mut lost = Lost::default();
    lost.unknown("filmdsl", &film.extra);
    let mut out = doc.clone();
    let mut seen = HashSet::new();
    for scene in &film.scenes {
        if !seen.insert(scene.id.as_str()) {
            return Err(invalid("a scene is listed twice"));
        }
        let Some(target) = out.scenes.iter_mut().find(|s| s.id == scene.id) else {
            return Err(invalid(format!("unknown scene: {}", scene.id)));
        };
        lost.unknown(&scene.id, &scene.extra);
        lost.unknown(&scene.id, &scene.heading.extra);
        let (interior, location, time) = index::heading_parts(&target.heading);
        let heading = &scene.heading;
        if (heading.interior.as_str(), heading.location.as_str(), heading.time.as_str()) != ("", "", "")
            && (heading.interior != interior || heading.location != location || heading.time != time)
        {
            lost.add(&scene.id, "a changed heading is not imported");
        }
        if let Some(missing) = scene.characters.iter().find(|id| !entities.contains(*id)) {
            return Err(invalid(format!("unknown character: {missing}")));
        }
        if !scene.facts.is_empty() {
            lost.add(&scene.id, "world facts are not imported");
        }
        let elements: HashSet<&str> = target.elements.iter().map(|e| e.id.as_str()).collect();
        let mut shots = Vec::with_capacity(scene.shots.len());
        for shot in &scene.shots {
            lost.unknown(&shot.id, &shot.extra);
            lost.unknown(&shot.id, &shot.movement.extra);
            let framing = match shot.framing.as_str() {
                "" => None,
                code => Some(FRAMINGS.iter().find(|(c, _)| *c == code).ok_or_else(|| invalid(format!("unknown framing: {code}")))?.1),
            };
            let location = Some(&shot.location).filter(|l| !l.is_empty());
            if let Some(missing) = shot.characters.iter().chain(location).find(|id| !entities.contains(*id)) {
                return Err(invalid(format!("unknown character or location: {missing}")));
            }
            if let Some(missing) = shot.dialogue.iter().find(|id| !elements.contains(id.as_str())) {
                return Err(invalid(format!("the scene has no element {missing}")));
            }
            shots.push(Shot {
                id: shot.id.clone(),
                name: shot.name.clone(),
                framing,
                lens_mm: shot.lens_mm,
                movement: shot.movement.kind,
                duration: shot.movement.duration_ticks,
                notes: shot.notes.clone(),
                characters: shot.characters.clone(),
                location: shot.location.clone(),
                dialogue: shot.dialogue.clone(),
                references: shot.references.clone(),
                frames: shot.frames.clone(),
            });
        }
        target.shots = shots;
    }
    if !lost.0.is_empty() && !allow_loss {
        return Err(Error::Fidelity { stage: "FilmDSL import", losses: lost.0 });
    }
    out.revision = doc.revision.checked_add(1).ok_or_else(|| invalid("revision overflow"))?;
    out.provenance.parent_sha256 = Some(doc.digest()?);
    out.provenance.last_changed_scene = None;
    out.validate()?;
    Ok((out, lost.0))
}

/// The same data in YAML block style, for reading. Scalars are written as JSON, which YAML reads.
pub fn to_yaml(film: &FilmDsl) -> Result<String> {
    let value = serde_json::to_value(film).map_err(|e| invalid(e.to_string()))?;
    let mut out = String::new();
    yaml(&value, 0, &mut out);
    if out.len() > MAX_JSON_BYTES {
        return Err(Error::Limit("FilmDSL larger than 32 MiB"));
    }
    Ok(out)
}

/// A map or list with something in it; anything else is written on one line.
fn nested(value: &Value) -> bool {
    value.as_object().is_some_and(|m| !m.is_empty()) || value.as_array().is_some_and(|a| !a.is_empty())
}

/// Depth is bounded: the value comes from our own types or passed serde_json's nesting limit.
fn yaml(value: &Value, indent: usize, out: &mut String) {
    let mut line = |key: String, value: &Value| {
        out.push_str(&" ".repeat(indent));
        out.push_str(&key);
        if nested(value) {
            out.push('\n');
            yaml(value, indent.saturating_add(2), out);
        } else {
            out.push(' ');
            out.push_str(&value.to_string());
            out.push('\n');
        }
    };
    match value {
        Value::Object(map) => map.iter().for_each(|(key, v)| line(format!("{}:", Value::from(key.as_str())), v)),
        Value::Array(list) => list.iter().for_each(|v| line("-".to_owned(), v)),
        _ => {}
    }
}
