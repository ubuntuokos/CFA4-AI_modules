//! Step-level approval (WP5; plan 4., 5. and 10. pont; D-G, D-I, AC-15).
//!
//! The crate keeps no approval store and does not link `cfa4-approval` (D-I): [`ApprovalPort`]
//! carries the `cfa4-approval` status values and the loop only asks for `PENDING_REVIEW` and reads
//! the person's decision. The port has **no** method that writes `APPROVED`: that entry comes only
//! from the `cfa4-approval` ledger through the human-only `ai.job.approve` command (ADR-0017), so
//! the crate cannot approve itself (AC-15).
//!
//! A writing tool call (D4) needs a person's `APPROVED` decision. `request_review` puts the step's
//! request in `PENDING_REVIEW`; `decision` waits for the person, the deadline (`Expired`) or
//! cancellation (`Cancelled`). Only `Approved` lets the tool call run; a rejection or an expiry
//! ends the run with a stable code (`AIJOB_APPROVAL_REJECTED`, `AIJOB_APPROVAL_EXPIRED`). Without
//! an approval port no writing tool call runs (`AIJOB_APPROVAL_REQUIRED`).
//!
//! License acceptance is not on this path: `ai.license_acceptance` is a different record and no
//! request here touches it.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::error::AiJobsError;

/// The `cfa4-approval` states (contract S1), with their names: the crate invents no other state
/// name for the same states (plan 5. pont).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApprovalStatus {
    Draft,
    PendingReview,
    Approved,
    Rejected,
    Superseded,
    Quarantined,
}

impl ApprovalStatus {
    /// The ledger's name for this state (`PENDING_REVIEW`, `APPROVED`, …).
    pub fn name(self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::PendingReview => "PENDING_REVIEW",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Superseded => "SUPERSEDED",
            Self::Quarantined => "QUARANTINED",
        }
    }
}

/// What one step's writing tool call asks a person to review.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApprovalRequest {
    /// The job's task id (the ledger's artifact id).
    pub task_id: String,
    /// The version under review: the step number, from 1.
    pub version: u32,
    /// The engine command the model asked for (a writing command).
    pub tool: String,
    /// The arguments the model gave.
    pub input: Value,
}

/// A person's decision on a pending step review.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApprovalDecision {
    Approved,
    Rejected,
    Expired,
    Cancelled,
}

impl ApprovalDecision {
    /// The name of the decision in the audit chain and the logs.
    pub fn name(self) -> &'static str {
        match self {
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Expired => "EXPIRED",
            Self::Cancelled => "CANCELLED",
        }
    }
}

/// The port to the approval ledger (D-I). The engine binds the real `cfa4-approval` ledger; the
/// crate can only ask for a review and read the decision, never approve (AC-15).
#[async_trait]
pub trait ApprovalPort: Send + Sync {
    /// Puts `request` in `PENDING_REVIEW` on the ledger (actor: the run or the agent) and returns
    /// the state the ledger now holds: `PendingReview`, or `Approved` when the same review is
    /// already approved there. The call never moves an entry to `APPROVED`.
    async fn request_review(&self, request: &ApprovalRequest) -> Result<ApprovalStatus, AiJobsError>;

    /// Waits for a person's decision on `(task_id, version)` until `deadline_ms` (the caller's
    /// clock, UTC milliseconds) or cancellation. Returns `Approved`, `Rejected`, `Expired` or
    /// `Cancelled`.
    async fn decision(&self, task_id: &str, version: u32, deadline_ms: u64, cancel: &CancellationToken) -> ApprovalDecision;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_status_names_are_the_approval_vocabulary() {
        for (status, name) in [
            (ApprovalStatus::Draft, "DRAFT"),
            (ApprovalStatus::PendingReview, "PENDING_REVIEW"),
            (ApprovalStatus::Approved, "APPROVED"),
            (ApprovalStatus::Rejected, "REJECTED"),
            (ApprovalStatus::Superseded, "SUPERSEDED"),
            (ApprovalStatus::Quarantined, "QUARANTINED"),
        ] {
            assert_eq!(status.name(), name);
            assert_eq!(serde_json::to_value(status).unwrap(), json!(name));
        }
        for (decision, name) in [
            (ApprovalDecision::Approved, "APPROVED"),
            (ApprovalDecision::Rejected, "REJECTED"),
            (ApprovalDecision::Expired, "EXPIRED"),
            (ApprovalDecision::Cancelled, "CANCELLED"),
        ] {
            assert_eq!(decision.name(), name);
            assert_eq!(serde_json::to_value(decision).unwrap(), json!(name));
        }
    }

    #[test]
    fn a_request_carries_the_step_and_the_tool_call() {
        let request = ApprovalRequest {
            task_id: "ai-job-0190a000-0000-7000-8000-000000000001-1".into(),
            version: 2,
            tool: "tasks.check".into(),
            input: json!({"id": "t"}),
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<ApprovalRequest>(&text).unwrap(), request);
        // a request cannot claim an approval of its own
        let hostile = r#"{"taskId":"t","version":1,"tool":"x","input":{},"approved":true}"#;
        assert!(serde_json::from_str::<ApprovalRequest>(hostile).is_err());
    }
}
