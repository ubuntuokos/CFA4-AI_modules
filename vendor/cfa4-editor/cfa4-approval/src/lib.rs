//! The approval core (S1) and the timeline adapter contract (S4) of the shared services, as pure logic.
//!
//! What this crate decides: which approval transitions are allowed and who may make them, what an
//! approved version is (and that it can never change), how a review against a baseline works, how an
//! agent session opens and closes, and what the one gate to the timeline looks like. What it does **not**
//! do: apply anything to a project. The atomic, revision-bound application of a plan is the editor's E1
//! (`plan.prepare` / `plan.commit` / `plan.discard`). The revision check and the prepared-plan types
//! live in [`plan`]; the engine applies a committed plan as one undo step. The timeline adapter
//! here is the interface that application plugs into (see the README).
//!
//! No file, clock, database or random access; all time is [`cfa4_time::Tick`] (R5.10).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

pub mod contact;
pub mod error;
pub mod ledger;
pub mod plan;
pub mod review;
pub mod session;
pub mod status;
pub mod timeline;

pub use contact::{ContactSheet, Take};
pub use error::ApprovalError;
pub use ledger::{Actor, ApprovalLedger, ApprovalRecord, Approved};
pub use plan::{PLAN_REVISION_CONFLICT, PlanDiff, PlanStep, PreparedPlan};
pub use review::{Change, ChangeKind, Review, Tack, TackKind, TackStore};
pub use session::{AgentSession, AuditFinding, Severity};
pub use status::ApprovalStatus;
pub use timeline::{ApplyMode, ProtectedKeys, TimelineAdapter};
