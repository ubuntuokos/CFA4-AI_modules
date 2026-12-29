// SPDX-License-Identifier: GPL-3.0-or-later
// Rust port of FA3 `src/fa3_screenplay.py` (ubuntuokos/Final-Architecture-v3.0,
// commit 2476ee7d8844a4964fabbd4e565dabfcd4cb982e, Apache-2.0, Copyright István Horváth).
//! Revisions and branches. The input document is never changed.

use crate::model::invalid;
use crate::{Document, Element, Result};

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
