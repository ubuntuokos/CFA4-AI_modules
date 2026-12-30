// SPDX-License-Identifier: GPL-3.0-or-later
//! Story development (CFA4-STORY-SCREENPLAY-001 4.2): logline, synopsis, treatment and the
//! dramatic outline. It is part of the screenplay document, so it has the same revisions, and a
//! branch is an alternative version of the story. Only CFA4 JSON carries it.

use serde::{Deserialize, Serialize};

use crate::model::invalid;
use crate::{Document, Error, Losses, Result};

pub const MAX_PROSE_BYTES: usize = 200 * 1024;
pub const MAX_NOTES: usize = 500;
const MAX_NOTE_TITLE_BYTES: usize = 500;
/// Upper bound of all story development text of one document.
const MAX_DEVELOPMENT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NoteKind {
    Act,
    Chapter,
    PlotLine,
    Conflict,
    TurningPoint,
    Ending,
}

/// One entry of the outline; the order of the list is the order of the story.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub kind: NoteKind,
    pub title: String,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Development {
    pub logline: String,
    pub synopsis: String,
    pub treatment: String,
    pub notes: Vec<Note>,
}

impl Development {
    pub fn is_empty(&self) -> bool {
        self.logline.is_empty() && self.synopsis.is_empty() && self.treatment.is_empty() && self.notes.is_empty()
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.notes.len() > MAX_NOTES {
            return Err(Error::Limit("story notes"));
        }
        let mut total = 0usize;
        let prose = [&self.logline, &self.synopsis, &self.treatment].into_iter().chain(self.notes.iter().map(|n| &n.text));
        for text in prose {
            if text.len() > MAX_PROSE_BYTES {
                return Err(Error::Limit("story text length"));
            }
            if text.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
                return Err(invalid("control characters are not allowed in story text"));
            }
            total = total.saturating_add(text.len());
        }
        for note in &self.notes {
            if note.title.trim().is_empty() || note.title.len() > MAX_NOTE_TITLE_BYTES || note.title.chars().any(char::is_control) {
                return Err(invalid("a story note needs a title of one line"));
            }
            total = total.saturating_add(note.title.len());
        }
        if total > MAX_DEVELOPMENT_BYTES {
            return Err(Error::Limit("story development larger than 2 MiB"));
        }
        Ok(())
    }
}

/// The next revision of `doc` with `development` in place of the old one.
pub fn set(doc: &Document, development: Development) -> Result<Document> {
    doc.validate()?;
    let mut out = doc.clone();
    out.development = development;
    out.revision = doc.revision.checked_add(1).ok_or_else(|| invalid("revision overflow"))?;
    out.provenance.parent_sha256 = Some(doc.digest()?);
    out.provenance.last_changed_scene = None;
    out.validate()?;
    Ok(out)
}

/// Exports of the script alone leave the story development behind.
pub(crate) fn report_loss(doc: &Document, losses: &mut Losses) {
    if !doc.development.is_empty() {
        losses.add("story development", "only CFA4 JSON keeps the logline, synopsis, treatment and outline");
    }
}
