//! CFA4 project memory core (layer L2, plan `CFA4-AGENTIC-INTELLIGENCE-001` chapter 6).
//!
//! Pure rules with no database and no I/O: who a project is ([`id`]), when a memory operation may
//! run at all ([`context`]), what a record may become and who may make it so ([`record`]), and how
//! records cross from one project to another ([`transfer`]). The `pmem` PostgreSQL schema belongs
//! to `cfa4-store`, which enforces the same boundary again with row-level security.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

pub mod context;
pub mod error;
pub mod id;
pub mod record;
pub mod transfer;

pub use context::{ProjectContext, SpaceEntry, SpaceState};
pub use error::PmemError;
pub use id::{MemorySpaceUuid, ProjectUuid, RecordId};
pub use record::{Actor, Category, KnowledgeType, Link, NewRecord, Provenance, Record, RecordState};
pub use transfer::{TransferPlan, TransferPreview, check_import};
