//! The approval ledger: an append-only record of every transition, and the only way to obtain an
//! [`Approved`] token.
//!
//! Rules enforced here (plan 5.1 / principle 7 and F4):
//! - only a person approves; an agent or a run never writes `APPROVED`;
//! - a *critical* change needs the person's explicit confirmation on top;
//! - a registered version never changes: the same id and version with other content is refused;
//! - approving a newer version supersedes the previously approved one, and that is recorded too.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::ApprovalError;
use crate::status::ApprovalStatus;

/// Most versions the ledger holds, most records it keeps, longest note.
pub const MAX_VERSIONS: usize = 100_000;
pub const MAX_RECORDS: usize = 1_000_000;
pub const MAX_NOTE_CHARS: usize = 200;

/// Who makes a change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Actor {
    User(String),
    Agent(String),
    Run(String),
    /// The ledger itself (automatic supersede).
    System,
}

/// One transition, as logged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    /// Position in the ledger, from 0.
    pub seq: u64,
    pub artifact: String,
    pub version: u32,
    pub from: ApprovalStatus,
    pub to: ApprovalStatus,
    pub actor: Actor,
    pub critical: bool,
    pub note: String,
}

/// Proof that a version is approved *now*. It can only be obtained from [`ApprovalLedger::approved`], so a
/// function that takes `&Approved` can never be handed an unapproved result: this is how "the timeline never
/// receives an unapproved result" is made a type rule, not a convention.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approved {
    artifact: String,
    version: u32,
    content_hash: String,
}

impl Approved {
    pub fn artifact(&self) -> &str {
        &self.artifact
    }
    pub fn version(&self) -> u32 {
        self.version
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

#[derive(Clone, Debug)]
struct Entry {
    content_hash: String,
    status: ApprovalStatus,
}

#[derive(Debug, Default)]
pub struct ApprovalLedger {
    entries: BTreeMap<(String, u32), Entry>,
    log: Vec<ApprovalRecord>,
}

fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl ApprovalLedger {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a new version as `DRAFT`. The same id and version again with the same content is a no-op;
    /// with other content it is refused (versions never change).
    pub fn register(&mut self, artifact: &str, version: u32, content_hash: &str) -> Result<(), ApprovalError> {
        if artifact.is_empty() || artifact.chars().count() > 128 {
            return Err(ApprovalError::new("APPROVAL_ARTIFACT_ID", "the artifact id must be 1..=128 characters"));
        }
        if version == 0 || !is_hash(content_hash) {
            return Err(ApprovalError::new("APPROVAL_VERSION_INVALID", "the version must be 1 or more and the hash 64 lowercase hex characters"));
        }
        let key = (artifact.to_string(), version);
        if let Some(e) = self.entries.get(&key) {
            return if e.content_hash == content_hash {
                Ok(())
            } else {
                Err(ApprovalError::new("APPROVAL_VERSION_IMMUTABLE", format!("version {version} of '{artifact}' exists with other content")))
            };
        }
        if self.entries.len() >= MAX_VERSIONS {
            return Err(ApprovalError::new("APPROVAL_LEDGER_FULL", "the ledger holds the most versions it may"));
        }
        self.entries.insert(key, Entry { content_hash: content_hash.to_string(), status: ApprovalStatus::Draft });
        Ok(())
    }

    pub fn status(&self, artifact: &str, version: u32) -> Option<ApprovalStatus> {
        self.entries.get(&(artifact.to_string(), version)).map(|e| e.status)
    }

    /// Moves a version along an allowed transition. Everything is checked before anything changes, so a
    /// refused call leaves the ledger as it was.
    ///
    /// `critical` marks a change that needs the person's explicit confirmation (`confirmed`) to be approved.
    pub fn transition(
        &mut self,
        artifact: &str,
        version: u32,
        to: ApprovalStatus,
        actor: Actor,
        critical: bool,
        confirmed: bool,
        note: &str,
    ) -> Result<ApprovalRecord, ApprovalError> {
        let key = (artifact.to_string(), version);
        let from = self
            .entries
            .get(&key)
            .map(|e| e.status)
            .ok_or_else(|| ApprovalError::new("APPROVAL_NOT_FOUND", format!("no version {version} of '{artifact}'")))?;
        if note.chars().count() > MAX_NOTE_CHARS {
            return Err(ApprovalError::new("APPROVAL_NOTE_TOO_LONG", format!("the note is longer than {MAX_NOTE_CHARS} characters")));
        }
        if !from.can_become(to) {
            return Err(ApprovalError::new("APPROVAL_TRANSITION", format!("{} cannot become {}", from.name(), to.name())));
        }
        if to == ApprovalStatus::Approved {
            if !matches!(actor, Actor::User(_)) {
                return Err(ApprovalError::new("APPROVAL_ONLY_USER_APPROVES", "only a person moves a version to APPROVED"));
            }
            if critical && !confirmed {
                return Err(ApprovalError::new("APPROVAL_CONFIRMATION_REQUIRED", "a critical change needs the person's explicit confirmation"));
            }
        }
        if actor == Actor::System {
            return Err(ApprovalError::new("APPROVAL_SYSTEM_ACTOR", "the system actor is reserved for automatic supersede"));
        }
        // An approval supersedes the older approved version of the same artifact: both records or none.
        let superseded: Option<u32> = (to == ApprovalStatus::Approved)
            .then(|| self.entries.iter().find(|((a, v), e)| a == artifact && *v != version && e.status == ApprovalStatus::Approved).map(|((_, v), _)| *v))
            .flatten();
        let needed = 1 + usize::from(superseded.is_some());
        if self.log.len() + needed > MAX_RECORDS {
            return Err(ApprovalError::new("APPROVAL_LEDGER_FULL", "the ledger log is full"));
        }
        // All checks passed: from here on nothing can fail.
        let mut out = None;
        if let Some(old) = superseded {
            if let Some(e) = self.entries.get_mut(&(artifact.to_string(), old)) {
                e.status = ApprovalStatus::Superseded;
            }
            self.push(artifact, old, ApprovalStatus::Approved, ApprovalStatus::Superseded, Actor::System, false, "superseded by a newer approval");
        }
        if let Some(e) = self.entries.get_mut(&key) {
            e.status = to;
            out = Some(self.push(artifact, version, from, to, actor, critical, note));
        }
        out.ok_or_else(|| ApprovalError::new("APPROVAL_NOT_FOUND", "the version vanished"))
    }

    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, artifact: &str, version: u32, from: ApprovalStatus, to: ApprovalStatus, actor: Actor, critical: bool, note: &str) -> ApprovalRecord {
        let rec = ApprovalRecord { seq: self.log.len() as u64, artifact: artifact.to_string(), version, from, to, actor, critical, note: note.to_string() };
        self.log.push(rec.clone());
        rec
    }

    /// The token for a version that is approved right now; `None` for any other state.
    pub fn approved(&self, artifact: &str, version: u32) -> Option<Approved> {
        let e = self.entries.get(&(artifact.to_string(), version))?;
        (e.status == ApprovalStatus::Approved).then(|| Approved { artifact: artifact.to_string(), version, content_hash: e.content_hash.clone() })
    }

    /// The whole log, oldest first.
    pub fn log(&self) -> &[ApprovalRecord] {
        &self.log
    }
}
