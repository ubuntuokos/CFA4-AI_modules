//! Every refusal is a value with a stable English code.

use crate::record::{Actor, RecordState};

/// Why a project memory operation was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PmemError {
    /// Not a canonical UUIDv7. Nothing falls back to another project.
    #[error("{0} is not a canonical UUIDv7")]
    BadId(&'static str),
    /// The registry has no memory space for this project.
    #[error("the project has no registered memory space")]
    UnknownProject,
    /// The registry row belongs to another project.
    #[error("the memory space belongs to another project")]
    ForeignSpace,
    /// The space waits for the user's "moved or copied" answer.
    #[error("the memory space is not usable until the user resolves it")]
    SpaceUnresolved,
    /// Something from another memory space reached an operation.
    #[error("the operation mixes two memory spaces")]
    CrossSpace,
    #[error("{actor:?} may not change a record from {from:?} to {to:?}")]
    Transition { from: RecordState, to: RecordState, actor: Actor },
    #[error("a verified fact must be validated or confirmed by the user")]
    UnprovenFact,
    #[error("validation needs evidence")]
    NoEvidence,
    #[error("only the user may do this")]
    HumanOnly,
    #[error("invalid {0}")]
    Invalid(&'static str),
    /// The approval was given for a different preview.
    #[error("the transfer changed after it was previewed")]
    PreviewChanged,
}

impl PmemError {
    pub fn code(&self) -> &'static str {
        match self {
            PmemError::BadId(_) => "PMEM_BAD_ID",
            PmemError::UnknownProject => "PMEM_UNKNOWN_PROJECT",
            PmemError::ForeignSpace => "PMEM_FOREIGN_SPACE",
            PmemError::SpaceUnresolved => "PMEM_SPACE_UNRESOLVED",
            PmemError::CrossSpace => "PMEM_CROSS_SPACE",
            PmemError::Transition { .. } => "PMEM_BAD_TRANSITION",
            PmemError::UnprovenFact => "PMEM_UNPROVEN_FACT",
            PmemError::NoEvidence => "PMEM_NO_EVIDENCE",
            PmemError::HumanOnly => "PMEM_HUMAN_ONLY",
            PmemError::Invalid(_) => "PMEM_INVALID",
            PmemError::PreviewChanged => "PMEM_PREVIEW_CHANGED",
        }
    }
}
