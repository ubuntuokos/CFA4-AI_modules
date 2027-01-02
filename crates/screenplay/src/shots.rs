// SPDX-License-Identifier: GPL-3.0-or-later
//! The storyboard of a scene: its shots and their frames (CFA4-CREATIVE-AI-WORKFLOW-001
//! 29.3, SB-AC-01…06). They are part of the screenplay document, so revisions, branches and
//! restore cover them. Camera marking itself belongs to CAM-MARK; these fields only describe.

use std::collections::HashSet;

use cfa4_time::Tick;
use serde::{Deserialize, Serialize};

use crate::model::invalid;
use crate::{Document, Error, Result};

const MAX_SHOTS: usize = 10_000;
const MAX_FRAMES: usize = 100_000;
const MAX_REFERENCES: usize = 64;
const MAX_ELEMENT_REFERENCES: usize = 10_000;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_LENS_MM: u16 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Framing {
    ExtremeCloseUp,
    CloseUp,
    MediumCloseUp,
    Medium,
    MediumLong,
    Long,
    ExtremeLong,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Movement {
    #[default]
    Static,
    Pan,
    Tilt,
    DollyIn,
    DollyOut,
    Truck,
    Crane,
    Handheld,
    Zoom,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    /// Empty in a request: one is assigned.
    #[serde(default)]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// A reference to a picture; never opened here.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    /// Empty in a request: one is assigned.
    #[serde(default)]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framing: Option<Framing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_mm: Option<u16>,
    #[serde(default)]
    pub movement: Movement,
    /// Exact time; zero means not decided.
    #[serde(default)]
    pub duration: Tick,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Character entity ids of the story.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub characters: Vec<String>,
    /// Location entity id of the story.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub location: String,
    /// Element ids of the scene that the shot covers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialogue: Vec<String>,
    /// Asset references; never opened here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<Frame>,
}

fn check_id(id: &str, what: &str) -> Result<()> {
    let ok = !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if ok { Ok(()) } else { Err(invalid(format!("invalid {what}"))) }
}

/// A story entity id, by the store's rule: 1 to 80 characters of any language (`C:ÉVA`).
fn check_entity(id: &str, what: &str) -> Result<()> {
    let ok = !id.is_empty() && id.chars().count() <= 80 && !id.chars().any(char::is_control);
    if ok { Ok(()) } else { Err(invalid(format!("invalid {what}"))) }
}

fn check_text(text: &str) -> Result<()> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(Error::Limit("storyboard text length"));
    }
    if text.chars().any(|c| c.is_control() && c != '\t' && c != '\n') {
        return Err(invalid("control characters are not allowed in a storyboard"));
    }
    Ok(())
}

/// Every shot and frame of the document.
pub(crate) fn validate(doc: &Document) -> Result<()> {
    let mut shot_ids = HashSet::new();
    let mut frame_ids = HashSet::new();
    for shot in doc.scenes.iter().flat_map(|s| &s.shots) {
        check_id(&shot.id, "shot id")?;
        if !shot_ids.insert(shot.id.as_str()) {
            return Err(invalid("shot ids must be unique"));
        }
        if shot_ids.len() > MAX_SHOTS {
            return Err(Error::Limit("shots"));
        }
        if shot.lens_mm.is_some_and(|mm| mm == 0 || mm > MAX_LENS_MM) {
            return Err(invalid("lens must be 1 to 2000 mm"));
        }
        if shot.duration < Tick::ZERO || shot.duration > Tick::MAX {
            return Err(invalid("invalid shot duration"));
        }
        check_text(&shot.name)?;
        check_text(&shot.notes)?;
        if shot.characters.len() > MAX_REFERENCES {
            return Err(Error::Limit("characters of a shot"));
        }
        for id in &shot.characters {
            check_entity(id, "character reference")?;
        }
        if !shot.location.is_empty() {
            check_entity(&shot.location, "location reference")?;
        }
        if shot.dialogue.len() > MAX_ELEMENT_REFERENCES || shot.references.len() > MAX_REFERENCES {
            return Err(Error::Limit("references of a shot"));
        }
        for id in &shot.dialogue {
            check_id(id, "element reference")?;
        }
        for reference in &shot.references {
            check_text(reference)?;
        }
        for frame in &shot.frames {
            check_id(&frame.id, "frame id")?;
            if !frame_ids.insert(frame.id.as_str()) {
                return Err(invalid("frame ids must be unique"));
            }
            if frame_ids.len() > MAX_FRAMES {
                return Err(Error::Limit("frames"));
            }
            check_text(&frame.description)?;
            check_text(&frame.image)?;
        }
    }
    Ok(())
}

/// Ids that no shot or frame of the document or of the request uses.
fn fresh(prefix: &str, used: &HashSet<String>, number: &mut u64) -> String {
    loop {
        *number = number.saturating_add(1);
        let id = format!("{prefix}-{number:06}");
        if !used.contains(&id) {
            return id;
        }
    }
}

/// A new revision with the shot list of one scene replaced: adding, editing, reordering and
/// removing shots and frames are all this. The script is not touched.
pub fn set_shots(doc: &Document, scene_id: &str, mut shots: Vec<Shot>) -> Result<Document> {
    doc.validate()?;
    if shots.len() > MAX_SHOTS || shots.iter().fold(0usize, |n, s| n.saturating_add(s.frames.len())) > MAX_FRAMES {
        return Err(Error::Limit("shots or frames"));
    }
    let every = || doc.scenes.iter().flat_map(|s| &s.shots).chain(&shots);
    let used_shots: HashSet<String> = every().map(|s| s.id.clone()).collect();
    let used_frames: HashSet<String> = every().flat_map(|s| &s.frames).map(|f| f.id.clone()).collect();
    let (mut shot_number, mut frame_number) = (0, 0);
    for shot in &mut shots {
        if shot.id.is_empty() {
            shot.id = fresh("shot", &used_shots, &mut shot_number);
        }
        for frame in &mut shot.frames {
            if frame.id.is_empty() {
                frame.id = fresh("frame", &used_frames, &mut frame_number);
            }
        }
    }
    let mut out = doc.clone();
    let Some(scene) = out.scenes.iter_mut().find(|s| s.id == scene_id) else {
        return Err(invalid(format!("unknown scene: {scene_id}")));
    };
    scene.shots = shots;
    out.revision = doc.revision.checked_add(1).ok_or_else(|| invalid("revision overflow"))?;
    out.provenance.parent_sha256 = Some(doc.digest()?);
    out.provenance.last_changed_scene = Some(scene_id.to_owned());
    out.validate()?;
    Ok(out)
}
