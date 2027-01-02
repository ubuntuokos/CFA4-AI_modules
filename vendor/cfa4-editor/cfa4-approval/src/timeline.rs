//! The timeline adapter (S4): the one gate to the timeline.
//!
//! This is a declared interface. It only writes through the editor's command layer (`CommandSpec`, never
//! the project model directly) and, once the editor's E1 exists, through `plan.prepare` / `plan.commit`
//! so that one application is one undo step. What can be inserted is an [`Approved`] token: the type has no
//! other constructor than the ledger, so the timeline never receives an unapproved result.

use cfa4_time::{Tick, TimeRange};

use crate::error::ApprovalError;
use crate::ledger::Approved;

/// How an approved result is applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ApplyMode {
    /// Replace the target range.
    Replace,
    /// Append after the target.
    Append,
    /// Mix over what is there.
    Mix,
    /// Put on a new layer (track).
    NewLayer,
    /// Wrap in a nested group.
    NestedGroup,
}

/// Keyframes that an application must not touch (user-set values), by `(target, property, time)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProtectedKeys {
    keys: Vec<(String, String, Tick)>,
}

impl ProtectedKeys {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn protect(&mut self, target: &str, property: &str, at: Tick) {
        let k = (target.to_string(), property.to_string(), at);
        if !self.keys.contains(&k) {
            self.keys.push(k);
        }
    }

    pub fn is_protected(&self, target: &str, property: &str, at: Tick) -> bool {
        self.keys.iter().any(|(t, p, a)| t == target && p == property && *a == at)
    }

    /// Of the proposed key times, those that may be written.
    pub fn writable(&self, target: &str, property: &str, times: &[Tick]) -> Vec<Tick> {
        times.iter().copied().filter(|t| !self.is_protected(target, property, *t)).collect()
    }
}

/// What the editor offers behind the gate. The editor implements it; this crate only declares it.
pub trait TimelineAdapter {
    /// Inserts an approved result: native, editable objects, one undo step.
    fn insert_approved(&mut self, item: &Approved, mode: ApplyMode, range: TimeRange, protected: &ProtectedKeys) -> Result<(), ApprovalError>;
    /// Shows two versions of a clip side by side (A/B), without changing the project.
    fn compare_versions(&self, a: &Approved, b: &Approved) -> Result<(), ApprovalError>;
    /// Where a reference (a recipe, a take) is used in the timeline.
    fn find_references(&self, artifact: &str) -> Vec<TimeRange>;
}
