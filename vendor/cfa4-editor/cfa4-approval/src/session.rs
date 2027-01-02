//! The agent session contract (W-2).
//!
//! Before a batch task: `begin` (a checkpoint and a lock on the person's undo). At the end: `end`, also on
//! failure. A concurrent edit makes the commit fail and the agent reads again. At hand-over the audit's
//! `hard` and `warning` findings are handed back, and the session stays open once.

use crate::error::ApprovalError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Hard,
    Warning,
    Review,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditFinding {
    pub rule: String,
    pub severity: Severity,
}

/// What `end` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The session is closed.
    Closed,
    /// `hard` or `warning` findings were handed back; the session stays open once more.
    HandedBack(Vec<AuditFinding>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSession {
    checkpoint: u64,
    handed_back: bool,
    open: bool,
}

impl AgentSession {
    /// Opens a session at `checkpoint_revision`; the caller locks the person's undo while it is open.
    pub fn begin(checkpoint_revision: u64) -> Self {
        Self { checkpoint: checkpoint_revision, handed_back: false, open: true }
    }

    pub fn checkpoint(&self) -> u64 {
        self.checkpoint
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the person's undo is locked.
    pub fn undo_locked(&self) -> bool {
        self.open
    }

    /// A commit is valid only if nobody else changed the project: `current_revision` must equal the revision
    /// the session last read. A mismatch is an error that leaves the session open; the agent reads again.
    pub fn commit_check(&self, read_revision: u64, current_revision: u64) -> Result<(), ApprovalError> {
        if !self.open {
            return Err(ApprovalError::new("APPROVAL_SESSION_CLOSED", "the session is closed"));
        }
        if read_revision != current_revision {
            return Err(ApprovalError::new("APPROVAL_STALE_REVISION", format!("read revision {read_revision}, project is at {current_revision}")));
        }
        Ok(())
    }

    /// Ends the session. With `hard` or `warning` findings and no earlier hand-back, the findings are
    /// returned and the session stays open; otherwise it closes. `failed` closes it whatever the findings.
    pub fn end(&mut self, findings: &[AuditFinding], failed: bool) -> Ended {
        let blocking: Vec<AuditFinding> = findings.iter().filter(|f| matches!(f.severity, Severity::Hard | Severity::Warning)).cloned().collect();
        if !failed && !blocking.is_empty() && !self.handed_back && self.open {
            self.handed_back = true;
            return Ended::HandedBack(blocking);
        }
        self.open = false;
        Ended::Closed
    }
}
