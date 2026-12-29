//! Moving knowledge between projects: forbidden unless the user approves a preview, and then only
//! as new copies. Import restores into the same project only.

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

use crate::context::ProjectContext;
use crate::error::PmemError;
use crate::id::{ProjectUuid, RecordId};
use crate::record::{Actor, Record, RecordState};

/// Most records in one transfer or import.
pub const MAX_RECORDS: usize = 10_000;

/// Source, target and the chosen records, checked.
#[derive(Clone, Debug)]
pub struct TransferPlan {
    source: ProjectContext,
    target: ProjectContext,
    records: Vec<Record>,
}

/// What the user sees before approving. Writes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferPreview {
    pub records: usize,
    /// SHA-256 over source, target and every record's id, version and state.
    pub hash: [u8; 32],
}

impl TransferPlan {
    pub fn new(source: ProjectContext, target: ProjectContext, records: Vec<Record>) -> Result<Self, PmemError> {
        if source.project() == target.project() || source.space() == target.space() {
            return Err(PmemError::Invalid("transfer target"));
        }
        if records.is_empty() || records.len() > MAX_RECORDS {
            return Err(PmemError::Invalid("record selection"));
        }
        let mut seen = std::collections::BTreeSet::new();
        for r in &records {
            source.check(&r.project_uuid, &r.memory_space_uuid)?;
            r.body.check()?;
            if !seen.insert(&r.record_id) {
                return Err(PmemError::Invalid("record selection"));
            }
        }
        Ok(Self { source, target, records })
    }

    pub fn preview(&self) -> TransferPreview {
        let mut h = Sha256::new();
        // Fixed-length or fixed-alphabet fields, so the concatenation is unambiguous.
        h.update(self.source.space().as_str());
        h.update(self.target.space().as_str());
        for r in &self.records {
            h.update(r.record_id.as_str());
            h.update(r.version.to_be_bytes());
            h.update([r.state as u8]);
        }
        TransferPreview { records: self.records.len(), hash: h.finalize().into() }
    }

    /// The copies to write into the target. `new_id` gives fresh ids; the origin stays in
    /// `provenance`, and a copy is never shared with its source. The source's confirmation does
    /// not travel: copies start `Generated`, and a verified fact arrives as an observation.
    pub fn apply(&self, actor: Actor, approved: &TransferPreview, mut new_id: impl FnMut() -> RecordId, now: DateTime<Utc>) -> Result<Vec<Record>, PmemError> {
        if actor != Actor::User {
            return Err(PmemError::HumanOnly);
        }
        if *approved != self.preview() {
            return Err(PmemError::PreviewChanged);
        }
        let mut used: std::collections::BTreeSet<RecordId> = self.records.iter().map(|r| r.record_id.clone()).collect();
        self.records
            .iter()
            .map(|r| {
                let id = new_id();
                if !used.insert(id.clone()) {
                    return Err(PmemError::Invalid("record id"));
                }
                let mut body = r.body.clone();
                if body.knowledge == crate::record::KnowledgeType::VerifiedFact {
                    body.knowledge = crate::record::KnowledgeType::Observation;
                }
                body.into_record(&self.target, id, now)
            })
            .collect()
    }
}

/// The whole bundle is accepted or refused: it must be this project's, every record included.
pub fn check_import(ctx: &ProjectContext, actor: Actor, bundle_project: &ProjectUuid, records: &[Record]) -> Result<(), PmemError> {
    if actor != Actor::User {
        return Err(PmemError::HumanOnly);
    }
    if bundle_project != ctx.project() {
        return Err(PmemError::ForeignSpace);
    }
    if records.len() > MAX_RECORDS {
        return Err(PmemError::Invalid("record selection"));
    }
    for r in records {
        ctx.check(&r.project_uuid, &r.memory_space_uuid)?;
        r.body.check()?;
        crate::record::check_fact(r.body.knowledge, r.state)?;
        if (r.state == RecordState::Superseded) != r.superseded_by.is_some() {
            return Err(PmemError::Invalid("successor"));
        }
    }
    Ok(())
}
