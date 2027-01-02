//! Review after agent work (W-1): a baseline, an entity-id diff, approve-all / revert-all, and Tacks.
//!
//! The baseline is the state the person accepted last. *Approve all* makes the current state the baseline
//! (nothing is logged); *revert all* returns the baseline to restore, as one undo step. Single changes are
//! not approved one by one (tried and dropped upstream, ADR 0115). The diff compares by entity id and never
//! infers a cause such as a ripple (ADR 0116). A Tack is a note, question or error tied to a time range; it
//! is not a marker, it is not in the project file and is not exported (ADR 0117).

use std::collections::BTreeMap;

use cfa4_time::TimeRange;
use serde::{Deserialize, Serialize};

use crate::error::ApprovalError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeKind {
    Added,
    Removed,
    Modified,
}

/// One difference between baseline and current, by entity id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub entity: u64,
    pub kind: ChangeKind,
}

/// A review of one agent session's work against a baseline revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    baseline: u64,
}

impl Review {
    /// Starts at the revision the person last accepted.
    pub fn new(baseline_revision: u64) -> Self {
        Self { baseline: baseline_revision }
    }

    pub fn baseline(&self) -> u64 {
        self.baseline
    }

    /// Entities by content hash in the baseline and now; the differences, by entity id, in id order.
    pub fn diff(baseline: &BTreeMap<u64, String>, current: &BTreeMap<u64, String>) -> Vec<Change> {
        let mut out = Vec::new();
        for (id, h) in baseline {
            match current.get(id) {
                None => out.push(Change { entity: *id, kind: ChangeKind::Removed }),
                Some(c) if c != h => out.push(Change { entity: *id, kind: ChangeKind::Modified }),
                Some(_) => {}
            }
        }
        for id in current.keys().filter(|id| !baseline.contains_key(id)) {
            out.push(Change { entity: *id, kind: ChangeKind::Added });
        }
        out.sort_by_key(|c| c.entity);
        out
    }

    /// *Approve all*: the current revision becomes the baseline. Nothing is logged. A revision older than
    /// the baseline is refused.
    pub fn approve_all(&mut self, current_revision: u64) -> Result<(), ApprovalError> {
        if current_revision < self.baseline {
            return Err(ApprovalError::new("APPROVAL_REVISION_BACKWARDS", "the current revision is older than the baseline"));
        }
        self.baseline = current_revision;
        Ok(())
    }

    /// *Revert all*: the revision to restore, as one undo step. The baseline stays.
    pub fn revert_all(&self) -> u64 {
        self.baseline
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TackKind {
    Note,
    Question,
    Error,
}

/// A comment on a time range. Not content: never part of the project file or an export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tack {
    pub id: u64,
    pub range: TimeRange,
    pub kind: TackKind,
    pub text: String,
    /// Hash of how the range played when the Tack was made.
    content_at_creation: String,
}

impl Tack {
    /// Stale when the range plays differently from when the Tack was made.
    pub fn is_stale(&self, content_now: &str) -> bool {
        self.content_at_creation != content_now
    }
}

/// Most Tacks and longest Tack text.
pub const MAX_TACKS: usize = 10_000;
pub const MAX_TACK_CHARS: usize = 1_000;

#[derive(Debug, Default)]
pub struct TackStore {
    tacks: Vec<Tack>,
    next_id: u64,
}

impl TackStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, range: TimeRange, kind: TackKind, text: &str, content_now: &str) -> Result<u64, ApprovalError> {
        if range.duration.0 <= 0 {
            return Err(ApprovalError::new("APPROVAL_TACK_RANGE", "a Tack needs a range with a positive duration"));
        }
        if text.chars().count() > MAX_TACK_CHARS {
            return Err(ApprovalError::new("APPROVAL_TACK_TEXT", format!("the text is longer than {MAX_TACK_CHARS} characters")));
        }
        if self.tacks.len() >= MAX_TACKS {
            return Err(ApprovalError::new("APPROVAL_TACK_FULL", "the Tack store is full"));
        }
        let id = self.next_id;
        self.next_id += 1;
        self.tacks.push(Tack { id, range, kind, text: text.to_string(), content_at_creation: content_now.to_string() });
        Ok(id)
    }

    /// A Tack follows the content: when the content moves by `delta` ticks, its range moves with it.
    pub fn follow(&mut self, id: u64, delta: cfa4_time::Tick) -> bool {
        match self.tacks.iter_mut().find(|t| t.id == id) {
            Some(t) => {
                t.range = TimeRange::new(t.range.start + delta, t.range.duration);
                true
            }
            None => false,
        }
    }

    pub fn get(&self, id: u64) -> Option<&Tack> {
        self.tacks.iter().find(|t| t.id == id)
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.tacks.len();
        self.tacks.retain(|t| t.id != id);
        self.tacks.len() != before
    }

    pub fn all(&self) -> &[Tack] {
        &self.tacks
    }
}
