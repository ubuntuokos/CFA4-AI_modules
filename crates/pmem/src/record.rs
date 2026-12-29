//! Records, their states and who may move them.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::context::ProjectContext;
use crate::error::PmemError;
use crate::id::{MemorySpaceUuid, ProjectUuid, RecordId};

/// Longest content of one record, in bytes.
pub const MAX_CONTENT: usize = 64 * 1024;
/// Longest `source`, tool or model name, file path or hash, in bytes.
pub const MAX_FIELD: usize = 4 * 1024;

/// The twelve memory categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Identity,
    Requirement,
    Architecture,
    Decision,
    Progress,
    TechnologyChoice,
    Asset,
    Workflow,
    ValidationResult,
    Blocker,
    History,
    Origin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeType {
    SourceData,
    Observation,
    Inference,
    VerifiedFact,
    UserDecision,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RecordState {
    Generated,
    PendingValidation,
    Validated,
    UserConfirmed,
    Rejected,
    Conflicted,
    Superseded,
}

/// Who is acting. The engine sets it; a caller never chooses its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    /// A model, a tool or an agent.
    Agent,
    System,
    /// A deterministic validator or a source match.
    Validator,
    /// A user gesture in the GUI (`human_only`).
    User,
}

impl RecordState {
    /// The state after `actor` asks for `to`. `evidence` says a validator has some.
    ///
    /// `Rejected` and `Superseded` are final (a restore writes a new version), and what the user
    /// confirmed only the user may reject or supersede.
    pub fn transition(self, to: RecordState, actor: Actor, evidence: bool) -> Result<RecordState, PmemError> {
        use RecordState::{Conflicted, Generated, PendingValidation, Rejected, Superseded, UserConfirmed, Validated};
        let refused = PmemError::Transition { from: self, to, actor };
        if self == to || matches!(self, Rejected | Superseded) || to == Generated {
            return Err(refused);
        }
        if self == UserConfirmed && matches!(to, Rejected | Superseded) && actor != Actor::User {
            return Err(PmemError::HumanOnly);
        }
        match to {
            PendingValidation if matches!(self, Generated | Conflicted) && actor == Actor::System => Ok(to),
            Validated if self == PendingValidation && actor == Actor::Validator => {
                if evidence {
                    Ok(to)
                } else {
                    Err(PmemError::NoEvidence)
                }
            }
            UserConfirmed if actor == Actor::User => Ok(to),
            UserConfirmed => Err(PmemError::HumanOnly),
            // An agent may ask for both (`memory.reject`, `memory.supersede`): nothing is deleted.
            Rejected | Superseded => Ok(to),
            Conflicted if matches!(actor, Actor::System | Actor::Validator) => Ok(to),
            _ => Err(refused),
        }
    }
}

/// A verified fact exists only validated or confirmed; the database has the same constraint.
pub fn check_fact(knowledge: KnowledgeType, state: RecordState) -> Result<(), PmemError> {
    let proven = matches!(state, RecordState::Validated | RecordState::UserConfirmed | RecordState::Superseded);
    if knowledge == KnowledgeType::VerifiedFact && !proven { Err(PmemError::UnprovenFact) } else { Ok(()) }
}

/// Where a record came from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub source_file: Option<String>,
    pub source_hash: Option<String>,
    pub tool: Option<String>,
    pub model: Option<String>,
    pub model_version: Option<String>,
    pub run_id: Option<String>,
    /// Calibrated confidence in thousandths. `None` when nothing calibrated it; never made up.
    pub confidence_milli: Option<u16>,
}

impl Provenance {
    pub fn check(&self) -> Result<(), PmemError> {
        let texts = [&self.source_file, &self.source_hash, &self.tool, &self.model, &self.model_version, &self.run_id];
        if texts.iter().any(|t| t.as_ref().is_some_and(|t| t.len() > MAX_FIELD)) {
            return Err(PmemError::Invalid("provenance"));
        }
        if self.confidence_milli.is_some_and(|c| c > 1000) {
            return Err(PmemError::Invalid("confidence"));
        }
        Ok(())
    }
}

/// What a caller hands in. It has no state and no space: both are decided here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewRecord {
    pub category: Category,
    pub knowledge: KnowledgeType,
    pub content: String,
    pub source: String,
    pub valid_from: Option<DateTime<Utc>>,
    pub valid_to: Option<DateTime<Utc>>,
    pub provenance: Provenance,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub memory_space_uuid: MemorySpaceUuid,
    pub project_uuid: ProjectUuid,
    pub record_id: RecordId,
    pub body: NewRecord,
    pub state: RecordState,
    pub version: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub superseded_by: Option<RecordId>,
}

impl NewRecord {
    pub fn check(&self) -> Result<(), PmemError> {
        if self.content.trim().is_empty() || self.content.len() > MAX_CONTENT {
            return Err(PmemError::Invalid("content"));
        }
        if self.source.trim().is_empty() || self.source.len() > MAX_FIELD {
            return Err(PmemError::Invalid("source"));
        }
        if matches!((self.valid_from, self.valid_to), (Some(from), Some(to)) if to < from) {
            return Err(PmemError::Invalid("validity period"));
        }
        self.provenance.check()
    }

    /// The first version in the context's own space. It starts `Generated`, also for a user: the
    /// confirmation is its own `human_only` step. A verified fact cannot be born.
    pub fn into_record(self, ctx: &ProjectContext, record_id: RecordId, now: DateTime<Utc>) -> Result<Record, PmemError> {
        self.check()?;
        check_fact(self.knowledge, RecordState::Generated)?;
        Ok(Record {
            memory_space_uuid: ctx.space().clone(),
            project_uuid: ctx.project().clone(),
            record_id,
            body: self,
            state: RecordState::Generated,
            version: 1,
            created_at: now,
            updated_at: now,
            superseded_by: None,
        })
    }
}

impl Record {
    /// The next version in state `to`. The caller keeps the old one in `pmem.versions`.
    /// `by` names the successor when `to` is `Superseded`.
    pub fn moved(
        &self,
        ctx: &ProjectContext,
        to: RecordState,
        actor: Actor,
        evidence: bool,
        by: Option<&Record>,
        now: DateTime<Utc>,
    ) -> Result<Record, PmemError> {
        ctx.check(&self.project_uuid, &self.memory_space_uuid)?;
        let state = self.state.transition(to, actor, evidence)?;
        check_fact(self.body.knowledge, state)?;
        let superseded_by = match (state, by) {
            (RecordState::Superseded, Some(new)) if new.record_id != self.record_id => {
                ctx.check(&new.project_uuid, &new.memory_space_uuid)?;
                Some(new.record_id.clone())
            }
            (RecordState::Superseded, _) | (_, Some(_)) => return Err(PmemError::Invalid("successor")),
            (_, None) => None,
        };
        let version = self.version.checked_add(1).ok_or(PmemError::Invalid("version"))?;
        Ok(Record { state, version, updated_at: now, superseded_by, ..self.clone() })
    }
}

/// A relation between two records of one space.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub memory_space_uuid: MemorySpaceUuid,
    pub from: RecordId,
    pub to: RecordId,
}

impl Link {
    pub fn between(ctx: &ProjectContext, from: &Record, to: &Record) -> Result<Link, PmemError> {
        ctx.check(&from.project_uuid, &from.memory_space_uuid)?;
        ctx.check(&to.project_uuid, &to.memory_space_uuid)?;
        if from.record_id == to.record_id {
            return Err(PmemError::Invalid("self link"));
        }
        Ok(Link { memory_space_uuid: ctx.space().clone(), from: from.record_id.clone(), to: to.record_id.clone() })
    }
}
