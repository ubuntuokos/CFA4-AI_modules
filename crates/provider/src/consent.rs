//! What may be sent where (§6.4): data classes and the user's consent. Pure decisions; giving and
//! withdrawing consent is a `human_only` engine command, and storing it is the store's job.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{EndpointClass, PolicyError};

/// Most consents in one set.
pub const MAX_CONSENTS: usize = 4096;
const MAX_DESTINATION: usize = 512;

/// The class of a piece of data. The order is the order of strictness: a payload of mixed or
/// doubtful origin takes the greatest class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataClass {
    /// A1: text the user typed.
    UserText,
    /// A2: text that comes from the project (transcript, metadata, description).
    ProjectText,
    /// A3: image, video or sound.
    Media,
    /// A0: secrets, keys, files outside the project, another project's memory.
    Private,
}

/// Where a piece of data comes from. The **sending** side states this from where it read the
/// data, never from what an agent says about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataOrigin {
    TypedByUser,
    ProjectText,
    ProjectMedia,
    Secret,
    OutsideProject,
    OtherProject,
    Unknown,
}

impl DataOrigin {
    #[must_use]
    pub fn class(self) -> DataClass {
        match self {
            DataOrigin::TypedByUser => DataClass::UserText,
            DataOrigin::ProjectText => DataClass::ProjectText,
            DataOrigin::ProjectMedia => DataClass::Media,
            DataOrigin::Secret | DataOrigin::OutsideProject | DataOrigin::OtherProject | DataOrigin::Unknown => DataClass::Private,
        }
    }
}

/// A project's id in its hyphenated lowercase form.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ProjectId(String);

impl ProjectId {
    /// # Errors
    /// [`PolicyError::Invalid`] when the text is not a UUID in that form.
    pub fn parse(text: &str) -> Result<Self, PolicyError> {
        let ok = text.len() == 36
            && text.bytes().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => b == b'-',
                _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
            });
        if ok { Ok(Self(text.to_owned())) } else { Err(PolicyError::Invalid("bad project id".into())) }
    }
}

impl TryFrom<String> for ProjectId {
    type Error = PolicyError;

    fn try_from(text: String) -> Result<Self, PolicyError> {
        Self::parse(&text)
    }
}

impl From<ProjectId> for String {
    fn from(id: ProjectId) -> Self {
        id.0
    }
}

/// One consent: this project may send this class to this endpoint **at this address**. An
/// endpoint that is later pointed elsewhere has no consent.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Consent {
    pub project: ProjectId,
    pub endpoint: String,
    pub destination: String,
    pub data: DataClass,
}

/// The consents in force.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsentSet(BTreeSet<Consent>);

impl ConsentSet {
    /// # Errors
    /// [`PolicyError::Invalid`]: a class nobody can consent to, a bad name or a full set.
    pub fn grant(&mut self, consent: Consent) -> Result<(), PolicyError> {
        if matches!(consent.data, DataClass::Private | DataClass::Media) {
            return Err(PolicyError::Invalid("no consent can be given for this kind of data".into()));
        }
        let named = |s: &str| !s.is_empty() && s.len() <= MAX_DESTINATION && !s.chars().any(char::is_control);
        if !named(&consent.endpoint) || !named(&consent.destination) {
            return Err(PolicyError::Invalid("bad endpoint or destination".into()));
        }
        if self.0.len() >= MAX_CONSENTS && !self.0.contains(&consent) {
            return Err(PolicyError::Invalid("too many consents".into()));
        }
        self.0.insert(consent);
        Ok(())
    }

    /// Withdraws one consent; true when it was in force.
    pub fn revoke(&mut self, consent: &Consent) -> bool {
        self.0.remove(consent)
    }

    #[must_use]
    pub fn has(&self, project: &ProjectId, endpoint: &str, destination: &str, data: DataClass) -> bool {
        self.0.iter().any(|c| c.project == *project && c.endpoint == endpoint && c.destination == destination && c.data == data)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Consent> {
        self.0.iter()
    }
}

/// Why data may not be sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum SendRefusal {
    #[error("private data is never sent to a server")]
    Private,
    #[error("images, video and sound do not leave this computer")]
    Media,
    #[error("there is no project to give consent for")]
    NoProject,
    #[error("the user has not allowed sending {0:?} to this endpoint")]
    NoConsent(DataClass),
    #[error("what the data is was not stated")]
    Unclassified,
}

/// One request's destination and content.
#[derive(Debug, Clone, Copy)]
pub struct Outgoing<'a> {
    pub class: EndpointClass,
    pub project: Option<&'a ProjectId>,
    pub endpoint: &'a str,
    pub destination: &'a str,
    /// The origin of every part of the payload.
    pub origins: &'a [DataOrigin],
}

impl Outgoing<'_> {
    /// Whether the payload may be sent.
    ///
    /// # Errors
    /// The first reason against it.
    pub fn admit(&self, consents: &ConsentSet) -> Result<(), SendRefusal> {
        if self.origins.is_empty() {
            return Err(SendRefusal::Unclassified);
        }
        if self.origins.iter().any(|o| o.class() == DataClass::Private) {
            return Err(SendRefusal::Private);
        }
        if self.class == EndpointClass::LocalServer {
            return Ok(());
        }
        let classes: BTreeSet<DataClass> = self.origins.iter().map(|o| o.class()).collect();
        if classes.contains(&DataClass::Media) {
            return Err(SendRefusal::Media);
        }
        let project = self.project.ok_or(SendRefusal::NoProject)?;
        match classes.into_iter().find(|&c| !consents.has(project, self.endpoint, self.destination, c)) {
            Some(missing) => Err(SendRefusal::NoConsent(missing)),
            None => Ok(()),
        }
    }
}
