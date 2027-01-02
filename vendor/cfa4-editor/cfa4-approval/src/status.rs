//! The six approval states (contract S1).

use serde::{Deserialize, Serialize};

/// Where a version stands in review. Only a person moves a version to `Approved`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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
    /// Allowed transitions: forward through review, `Superseded` only from `Approved`, `Quarantined`
    /// from anywhere except itself and never left, back to `Draft` only from `Rejected`.
    pub fn can_become(self, to: ApprovalStatus) -> bool {
        use ApprovalStatus::*;
        match (self, to) {
            (Draft, PendingReview) | (PendingReview, Approved) | (PendingReview, Rejected) | (Rejected, Draft) | (Approved, Superseded) => true,
            (Quarantined, _) => false,
            (_, Quarantined) => true,
            _ => false,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ApprovalStatus::Draft => "DRAFT",
            ApprovalStatus::PendingReview => "PENDING_REVIEW",
            ApprovalStatus::Approved => "APPROVED",
            ApprovalStatus::Rejected => "REJECTED",
            ApprovalStatus::Superseded => "SUPERSEDED",
            ApprovalStatus::Quarantined => "QUARANTINED",
        }
    }
}
