// SPDX-License-Identifier: GPL-3.0-or-later
// Rust port of FA3 `src/fa3_screenplay.py` (ubuntuokos/Final-Architecture-v3.0,
// commit 2476ee7d8844a4964fabbd4e565dabfcd4cb982e, Apache-2.0, Copyright István Horváth).
//! Revisions and branches. The input document is never changed.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::model::invalid;
use crate::{Document, Element, ElementKind, Losses, Origin, Profile, Result, Scene, SceneCard, SourceFormat};

/// The next revision of `base` with the content of `text` (the same script re-imported after
/// editing). Unchanged scenes and elements keep their ids, origin and what the text format cannot
/// express (shots, mixed inline styles); new or changed ones are the user's.
pub fn revise(base: &Document, text: &Document) -> Result<Document> {
    base.validate()?;
    text.validate()?;
    let mut scenes: HashMap<(&str, Option<&str>), VecDeque<&Scene>> = HashMap::new();
    for scene in &base.scenes {
        scenes.entry((scene.heading.as_str(), scene.number.as_deref())).or_default().push_back(scene);
    }
    let mut elements: HashMap<(ElementKind, String), VecDeque<&Element>> = HashMap::new();
    for element in base.elements() {
        elements.entry((text_kind(element.kind), element.text.clone())).or_default().push_back(element);
    }
    let mut scene_ids = Ids::new("scene", base.scenes.iter().map(|s| s.id.as_str()));
    let mut element_ids = Ids::new("el", base.elements().map(|e| e.id.as_str()));
    let mut keep = |new: &Element| match elements.get_mut(&(text_kind(new.kind), new.text.clone())).and_then(VecDeque::pop_front) {
        Some(old) if new.spans.is_empty() && old.spans.windows(2).any(|w| matches!(w, [a, b] if a.styles != b.styles)) => old.clone(),
        Some(old) if old.spans == new.spans => old.clone(),
        Some(old) => Element { kind: old.kind, spans: new.spans.clone(), origin: Origin::User, ..old.clone() },
        None => Element { id: element_ids.next(), origin: Origin::User, ..new.clone() },
    };

    let mut out = base.clone();
    out.title_lines.clone_from(&text.title_lines);
    out.preamble = text.preamble.iter().map(&mut keep).collect();
    out.scenes = text
        .scenes
        .iter()
        .map(|scene| {
            let old = scenes.get_mut(&(scene.heading.as_str(), scene.number.as_deref())).and_then(VecDeque::pop_front);
            Scene {
                id: old.map_or_else(|| scene_ids.next(), |old| old.id.clone()),
                heading: scene.heading.clone(),
                number: scene.number.clone(),
                elements: scene.elements.iter().map(&mut keep).collect(),
                // the text has no scene cards or shots: keep those of the same scene
                card: old.map(|old| old.card.clone()).unwrap_or_default(),
                shots: old.map(|old| old.shots.clone()).unwrap_or_default(),
            }
        })
        .collect();
    // a line that the edit removed or rewrote is no longer covered by a shot
    for scene in &mut out.scenes {
        let elements: HashSet<&str> = scene.elements.iter().map(|e| e.id.as_str()).collect();
        for shot in &mut scene.shots {
            shot.dialogue.retain(|id| elements.contains(id.as_str()));
        }
    }
    out.revision = base.revision.checked_add(1).ok_or_else(|| invalid("revision overflow"))?;
    out.provenance.source_format = SourceFormat::Native;
    out.provenance.parent_sha256 = Some(base.digest()?);
    out.provenance.last_changed_scene = None;
    out.validate()?;
    Ok(out)
}

/// Text formats have no shot element: it comes back as action.
fn text_kind(kind: ElementKind) -> ElementKind {
    if kind == ElementKind::Shot { ElementKind::Action } else { kind }
}

/// Fresh ids that never repeat one of the base document.
struct Ids {
    prefix: &'static str,
    used: HashSet<String>,
    number: u64,
}

impl Ids {
    fn new<'a>(prefix: &'static str, used: impl Iterator<Item = &'a str>) -> Self {
        Self { prefix, used: used.map(str::to_owned).collect(), number: 0 }
    }

    fn next(&mut self) -> String {
        loop {
            self.number = self.number.saturating_add(1);
            let id = format!("{}-{:06}", self.prefix, self.number);
            if !self.used.contains(&id) {
                return id;
            }
        }
    }
}

/// An independent alternative continuation of `doc`.
pub fn fork_branch(doc: &Document, branch_id: &str) -> Result<Document> {
    doc.validate()?;
    let safe = branch_id.starts_with(|c: char| c.is_ascii_alphanumeric());
    if !safe || branch_id == doc.branch_id {
        return Err(invalid("a new branch needs a distinct, safe name"));
    }
    let mut out = doc.clone();
    out.branch_id = branch_id.to_owned();
    out.revision = 1;
    out.provenance.parent_sha256 = Some(doc.digest()?);
    out.provenance.parent_branch = Some(doc.branch_id.clone());
    out.provenance.last_changed_scene = None;
    out.validate()?;
    Ok(out)
}

/// A new revision with another project type and/or language; the script is not touched.
pub fn settings(doc: &Document, profile: Option<Profile>, language: Option<&str>) -> Result<Document> {
    doc.validate()?;
    let mut out = doc.clone();
    out.profile = profile.unwrap_or(doc.profile);
    if let Some(language) = language {
        out.language = language.to_owned();
    }
    out.revision = doc.revision.checked_add(1).ok_or_else(|| invalid("revision overflow"))?;
    out.provenance.parent_sha256 = Some(doc.digest()?);
    out.provenance.last_changed_scene = None;
    out.validate()?;
    Ok(out)
}

/// A new revision in which every scene has a number. Existing numbers never change (locked
/// script): with none yet the scenes become 1, 2, 3…, otherwise a new scene takes the previous
/// number with a letter (4A, 4B), or `0A` before the first numbered one.
pub fn number_scenes(doc: &Document) -> Result<Document> {
    doc.validate()?;
    let mut out = doc.clone();
    let mut used: HashSet<String> = out.scenes.iter().filter_map(|s| s.number.clone()).collect();
    let fresh = used.is_empty();
    let mut previous = String::from("0");
    let mut letter = 0u32;
    for (position, scene) in out.scenes.iter_mut().enumerate() {
        if let Some(number) = &scene.number {
            previous.clone_from(number);
            letter = 0;
            continue;
        }
        let number = if fresh {
            position.saturating_add(1).to_string()
        } else {
            loop {
                let number = format!("{previous}{}", letters(letter));
                letter = letter.saturating_add(1);
                if !used.contains(&number) {
                    break number;
                }
            }
        };
        used.insert(number.clone());
        scene.number = Some(number);
    }
    out.revision = doc.revision.checked_add(1).ok_or_else(|| invalid("revision overflow"))?;
    out.provenance.parent_sha256 = Some(doc.digest()?);
    out.provenance.last_changed_scene = None;
    out.validate()?;
    Ok(out)
}

/// A, B … Z, AA, AB … for 0, 1 … 25, 26, 27.
fn letters(mut index: u32) -> String {
    let mut out = Vec::new();
    loop {
        out.push(char::from_u32('A' as u32 + index % 26).unwrap_or('A'));
        index /= 26;
        if index == 0 {
            break;
        }
        index -= 1;
    }
    out.iter().rev().collect()
}

/// A new revision with another card on one scene; the script is not touched.
pub fn set_card(doc: &Document, scene_id: &str, card: SceneCard) -> Result<Document> {
    doc.validate()?;
    let mut out = doc.clone();
    let Some(scene) = out.scenes.iter_mut().find(|s| s.id == scene_id) else {
        return Err(invalid(format!("unknown scene: {scene_id}")));
    };
    scene.card = card;
    out.revision = doc.revision.checked_add(1).ok_or_else(|| invalid("revision overflow"))?;
    out.provenance.parent_sha256 = Some(doc.digest()?);
    out.provenance.last_changed_scene = Some(scene_id.to_owned());
    out.validate()?;
    Ok(out)
}

/// Exports of the script alone leave the scene cards behind.
pub(crate) fn report_card_loss(doc: &Document, losses: &mut Losses) {
    if doc.scenes.iter().any(|s| !s.card.is_empty()) {
        losses.add("scene cards", "only CFA4 JSON keeps the scene function, state and comment");
    }
    if doc.scenes.iter().any(|s| !s.shots.is_empty()) {
        losses.add("storyboard", "only CFA4 JSON keeps the shots and frames");
    }
}

/// A new revision with one scene's heading and/or elements replaced.
pub fn edit_scene(doc: &Document, scene_id: &str, heading: Option<&str>, elements: Option<Vec<Element>>) -> Result<Document> {
    doc.validate()?;
    let mut out = doc.clone();
    let Some(scene) = out.scenes.iter_mut().find(|s| s.id == scene_id) else {
        return Err(invalid(format!("unknown scene: {scene_id}")));
    };
    if let Some(heading) = heading {
        scene.heading = heading.to_owned();
    }
    if let Some(elements) = elements {
        scene.elements = elements;
    }
    out.revision = doc.revision.checked_add(1).ok_or_else(|| invalid("revision overflow"))?;
    out.provenance.parent_sha256 = Some(doc.digest()?);
    out.provenance.last_changed_scene = Some(scene_id.to_owned());
    out.validate()?;
    Ok(out)
}
