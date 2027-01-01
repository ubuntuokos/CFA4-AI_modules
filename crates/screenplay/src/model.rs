// SPDX-License-Identifier: GPL-3.0-or-later
// Rust port of FA3 `src/fa3_screenplay.py` (ubuntuokos/Final-Architecture-v3.0,
// commit 2476ee7d8844a4964fabbd4e565dabfcd4cb982e, Apache-2.0, Copyright István Horváth).
//! Document types, limits, validation and fidelity receipts.

use crate::Shot;
use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::development::Development;

pub const SCHEMA: &str = "cfa4.screenplay/1";
/// Upper bound of a Fountain or FDX source.
pub const MAX_SOURCE_BYTES: usize = 5 * 1024 * 1024;
/// Upper bound of a CFA4 JSON document (ids and spans make it larger than its source).
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_SCENES: usize = 3_000;
const MAX_CARD_BYTES: usize = 16 * 1024;
/// Elements of the whole document, the preamble included.
pub const MAX_ELEMENTS: usize = 30_000;
pub const MAX_TITLE_LINES: usize = 200;
pub const MAX_SPANS: usize = 1_000;
const MAX_ID_BYTES: usize = 80;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("limit exceeded: {0}")]
    Limit(&'static str),
    #[error("{stage} would lose content (allow the loss explicitly): {}", summary(.losses))]
    Fidelity { stage: &'static str, losses: Vec<Loss> },
}

pub type Result<T> = std::result::Result<T, Error>;

fn summary(losses: &[Loss]) -> String {
    losses.iter().take(4).map(|l| format!("{}: {}", l.at, l.reason)).collect::<Vec<_>>().join("; ")
}

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Profile {
    #[default]
    Feature,
    TvMovie,
    Episodic,
    Commercial,
    LiveBroadcast,
    Short,
    Series,
    Documentary,
    MusicVideo,
    Animation,
    GameStory,
    Interactive,
    /// A custom project.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ElementKind {
    Action,
    Character,
    Parenthetical,
    Dialogue,
    Transition,
    Shot,
}

/// Who wrote an element (plan 25: `USER` / `AI` / `IMPORTED_REFERENCE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Origin {
    User,
    Ai,
    ImportedReference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Style {
    Bold,
    Italic,
    Underline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub text: String,
    pub styles: BTreeSet<Style>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Element {
    pub id: String,
    pub kind: ElementKind,
    pub text: String,
    /// Empty for unstyled text; otherwise the spans concatenate to `text`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
    pub origin: Origin,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub id: String,
    pub heading: String,
    pub number: Option<String>,
    pub elements: Vec<Element>,
    #[serde(default, skip_serializing_if = "SceneCard::is_empty")]
    pub card: SceneCard,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shots: Vec<Shot>,
}

/// What the writer notes about a scene; it is not part of the script text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SceneCard {
    /// What the scene does in the story.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub function: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comment: String,
}

impl SceneCard {
    pub fn is_empty(&self) -> bool {
        self.function.is_empty() && self.state.is_empty() && self.comment.is_empty()
    }

    fn validate(&self) -> Result<()> {
        for text in [&self.function, &self.state, &self.comment] {
            if text.len() > MAX_CARD_BYTES {
                return Err(Error::Limit("scene card text length"));
            }
        }
        if self.function.chars().chain(self.state.chars()).any(char::is_control) || self.comment.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
            return Err(invalid("control characters are not allowed in a scene card"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SourceFormat {
    #[default]
    Native,
    Fountain,
    Fdx,
    /// Export only (plain-text screenplay layout).
    Text,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    pub source_format: SourceFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_changed_scene: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub schema: String,
    pub story_id: String,
    pub branch_id: String,
    pub revision: u64,
    pub profile: Profile,
    /// Language of the script as a short tag such as `hu`; empty when not set.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
    pub title_lines: Vec<String>,
    /// Elements before the first scene heading (for example `FADE IN:`).
    pub preamble: Vec<Element>,
    pub scenes: Vec<Scene>,
    pub provenance: Provenance,
    #[serde(default, skip_serializing_if = "Development::is_empty")]
    pub development: Development,
}

impl Document {
    /// An empty screenplay ("üres" project template).
    pub fn new(story_id: impl Into<String>, profile: Profile) -> Result<Self> {
        let doc = Self {
            schema: SCHEMA.to_owned(),
            story_id: story_id.into(),
            branch_id: "main".to_owned(),
            revision: 1,
            profile,
            language: String::new(),
            title_lines: Vec::new(),
            preamble: Vec::new(),
            scenes: Vec::new(),
            provenance: Provenance::default(),
            development: Development::default(),
        };
        doc.validate()?;
        Ok(doc)
    }

    /// All elements in reading order.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.preamble.iter().chain(self.scenes.iter().flat_map(|s| s.elements.iter()))
    }

    /// SHA-256 of the canonical JSON form.
    pub fn digest(&self) -> Result<String> {
        let bytes = serde_json::to_vec(self).map_err(|e| invalid(e.to_string()))?;
        Ok(sha256_hex(&bytes))
    }

    pub fn validate(&self) -> Result<()> {
        if self.schema != SCHEMA {
            return Err(invalid("unknown screenplay schema"));
        }
        self.development.validate()?;
        check_id(&self.story_id, "story id")?;
        check_id(&self.branch_id, "branch id")?;
        if self.revision == 0 {
            return Err(invalid("revision starts at 1"));
        }
        if self.language.len() > 35 || !self.language.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(invalid("invalid language tag"));
        }
        if self.title_lines.len() > MAX_TITLE_LINES {
            return Err(Error::Limit("title lines"));
        }
        for line in &self.title_lines {
            check_text(line)?;
        }
        if self.scenes.len() > MAX_SCENES {
            return Err(Error::Limit("scenes"));
        }
        let count = self.scenes.iter().fold(self.preamble.len(), |n, s| n.saturating_add(s.elements.len()));
        if count > MAX_ELEMENTS {
            return Err(Error::Limit("elements"));
        }
        let mut scene_ids = HashSet::new();
        for scene in &self.scenes {
            check_id(&scene.id, "scene id")?;
            if !scene_ids.insert(scene.id.as_str()) {
                return Err(invalid("scene ids must be unique"));
            }
            if scene.heading.trim().is_empty() {
                return Err(invalid("missing scene heading"));
            }
            check_text(&scene.heading)?;
            scene.card.validate()?;
            if let Some(number) = &scene.number {
                if number.is_empty() || number.len() > 48 || number.contains('#') {
                    return Err(invalid("invalid scene number"));
                }
                check_text(number)?;
            }
        }
        crate::shots::validate(self)?;
        let mut element_ids = HashSet::new();
        for element in self.elements() {
            check_id(&element.id, "element id")?;
            if !element_ids.insert(element.id.as_str()) {
                return Err(invalid("element ids must be unique"));
            }
            check_text(&element.text)?;
            if element.spans.len() > MAX_SPANS {
                return Err(Error::Limit("style spans"));
            }
            if !element.spans.is_empty() {
                let joined: String = element.spans.iter().map(|s| s.text.as_str()).collect();
                if joined != element.text {
                    return Err(invalid("style spans do not match the element text"));
                }
            }
        }
        Ok(())
    }
}

fn check_id(id: &str, what: &str) -> Result<()> {
    let ok = !id.is_empty() && id.len() <= MAX_ID_BYTES && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if ok { Ok(()) } else { Err(invalid(format!("invalid {what}"))) }
}

/// One line of text that every format (XML included) can carry.
fn check_text(text: &str) -> Result<()> {
    if text.len() > MAX_SOURCE_BYTES {
        return Err(Error::Limit("text length"));
    }
    if text.chars().any(|c| (c.is_control() && c != '\t') || matches!(c, '\u{fffe}' | '\u{ffff}' | '\u{2028}' | '\u{2029}')) {
        return Err(invalid("control characters and line breaks are not allowed in a screenplay line"));
    }
    Ok(())
}

pub(crate) fn check_source(source: &str) -> Result<()> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(Error::Limit("source larger than 5 MiB"));
    }
    if source.contains('\0') {
        return Err(invalid("NUL is not allowed in a screenplay"));
    }
    Ok(())
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loss {
    /// Where (`line 12`, an element or scene id).
    pub at: String,
    pub reason: String,
}

/// What an import or export did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub format: SourceFormat,
    /// SHA-256 of the imported source, or of the exported document.
    pub source_sha256: String,
    /// Empty means the supported subset was carried over completely.
    pub losses: Vec<Loss>,
}

impl Receipt {
    pub fn is_lossy(&self) -> bool {
        !self.losses.is_empty()
    }
}

/// Collects losses; stops collecting (but stays lossy) after a bounded number.
#[derive(Default)]
pub(crate) struct Losses(pub(crate) Vec<Loss>);

impl Losses {
    pub(crate) fn add(&mut self, at: impl Into<String>, reason: impl Into<String>) {
        if self.0.len() < 1_000 {
            self.0.push(Loss { at: at.into(), reason: reason.into() });
        }
    }

    pub(crate) fn finish(self, stage: &'static str, format: SourceFormat, source_sha256: String, allow_loss: bool) -> Result<Receipt> {
        if !self.0.is_empty() && !allow_loss {
            return Err(Error::Fidelity { stage, losses: self.0 });
        }
        Ok(Receipt { format, source_sha256, losses: self.0 })
    }
}

/// Builds an imported document: sequential ids, `IMPORTED_REFERENCE` origin.
#[derive(Default)]
pub(crate) struct Builder {
    pub(crate) title_lines: Vec<String>,
    preamble: Vec<Element>,
    scenes: Vec<Scene>,
    elements: usize,
}

impl Builder {
    pub(crate) fn scene(&mut self, heading: String, number: Option<String>) -> Result<()> {
        if self.scenes.len() >= MAX_SCENES {
            return Err(Error::Limit("scenes"));
        }
        let id = format!("scene-{:06}", self.scenes.len().saturating_add(1));
        self.scenes.push(Scene { id, heading, number, elements: Vec::new(), card: SceneCard::default(), shots: Vec::new() });
        Ok(())
    }

    pub(crate) fn element(&mut self, kind: ElementKind, text: String, spans: Vec<Span>) -> Result<()> {
        if self.elements >= MAX_ELEMENTS {
            return Err(Error::Limit("elements"));
        }
        self.elements = self.elements.saturating_add(1);
        let element = Element { id: format!("el-{:06}", self.elements), kind, text, spans, origin: Origin::ImportedReference };
        match self.scenes.last_mut() {
            Some(scene) => scene.elements.push(element),
            None => self.preamble.push(element),
        }
        Ok(())
    }

    pub(crate) fn build(self, profile: Profile, source_format: SourceFormat) -> Result<Document> {
        let content = serde_json::to_vec(&(&self.title_lines, &self.preamble, &self.scenes)).map_err(|e| invalid(e.to_string()))?;
        let story_id = format!("story-{}", sha256_hex(&content).chars().take(20).collect::<String>());
        let mut doc = Document::new(story_id, profile)?;
        doc.title_lines = self.title_lines;
        doc.preamble = self.preamble;
        doc.scenes = self.scenes;
        doc.provenance.source_format = source_format;
        doc.validate()?;
        Ok(doc)
    }
}

/// Compares the script content of an export with its read-back; ids and origin are not carried by
/// Fountain or FDX (CFA4 JSON keeps them).
pub(crate) fn compare_content(original: &Document, reread: &Document, losses: &mut Losses) {
    const REASON: &str = "does not survive a round trip";
    let same = |a: &Element, b: &Element| a.kind == b.kind && a.text == b.text && styled(&a.spans) == styled(&b.spans);
    if original.title_lines != reread.title_lines {
        losses.add("title page", REASON);
    }
    let blocks =
        |d: &'_ Document| -> Vec<(String, String, Option<String>)> { d.scenes.iter().map(|s| (s.id.clone(), s.heading.clone(), s.number.clone())).collect() };
    let (a, b) = (blocks(original), blocks(reread));
    if a.len() != b.len() {
        losses.add("scenes", "the number of scenes changes on a round trip");
    }
    for ((id, heading, number), (_, other_heading, other_number)) in a.iter().zip(&b) {
        if heading != other_heading || number != other_number {
            losses.add(id.as_str(), REASON);
        }
    }
    let mut left = original.elements();
    let mut right = reread.elements();
    loop {
        match (left.next(), right.next()) {
            (None, None) => break,
            (Some(a), Some(b)) if same(a, b) => {}
            (Some(a), _) => {
                losses.add(a.id.as_str(), REASON);
                break;
            }
            (None, Some(_)) => {
                losses.add("elements", "a round trip adds content");
                break;
            }
        }
    }
    let per_scene = |d: &Document| -> Vec<usize> { std::iter::once(d.preamble.len()).chain(d.scenes.iter().map(|s| s.elements.len())).collect() };
    if per_scene(original) != per_scene(reread) {
        losses.add("scenes", "elements move between scenes on a round trip");
    }
}

/// Spans as per-character styling, so that differently split but equal styling compares equal.
fn styled(spans: &[Span]) -> Vec<(char, &BTreeSet<Style>)> {
    if spans.iter().all(|s| s.styles.is_empty()) {
        return Vec::new();
    }
    spans.iter().flat_map(|s| s.text.chars().map(move |c| (c, &s.styles))).collect()
}
