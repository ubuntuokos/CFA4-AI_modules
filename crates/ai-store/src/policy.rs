//! Proposed GPU rules and what a person decided about them (`CFA4-DONOR-UPSTASH-WORKFLOW-001`
//! 8.3). Anything may propose; only a human gesture approves, rejects or revokes (R5.12). Both
//! tables are append-only, and the version of the rules in force is the newest event.

use cfa4_ai_runtime_api::{GpuRule, GpuRuleContent, GpuRuleSet};
use cfa4_store::StoreError;
use cfa4_store::ext::{check_text, postgres_error};
use cfa4_workforce::{HumanDecision, HumanDecisionKind, satisfy_human_gate};
use serde::Serialize;
use tokio_postgres::Row;

use super::{AiStore, MAX_ROWS, corrupt};

/// Most decisions one proposal cites.
const MAX_EVIDENCE: usize = 32;

fn refused(detail: impl Into<String>) -> StoreError {
    StoreError::Query { detail: detail.into() }
}

/// What a person does with a proposal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyAction {
    Approve,
    Reject,
    /// Take an approved rule out of force.
    Revoke,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyState {
    Proposed,
    Approved,
    Rejected,
    Revoked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyCandidate {
    pub candidate_id: String,
    pub content: GpuRuleContent,
    /// The decisions that the proposal rests on.
    pub evidence: Vec<String>,
    pub proposed_by: String,
    pub state: PolicyState,
    /// The event that set the state; 0 while it is only proposed.
    pub version: u64,
    pub decided_by: Option<String>,
    pub reason: Option<String>,
}

const SELECT: &str = "SELECT c.candidate_id, c.content, c.evidence, c.proposed_by, e.state, e.event_id, e.decided_by, e.reason \
    FROM ai.policy_candidate c LEFT JOIN LATERAL \
    (SELECT state, event_id, decided_by, reason FROM ai.policy_event WHERE candidate_id = c.candidate_id ORDER BY event_id DESC LIMIT 1) e ON true";

fn candidate(row: &Row) -> Result<PolicyCandidate, StoreError> {
    let bad = |e: tokio_postgres::Error| corrupt("ai.policy_candidate", e);
    let content: serde_json::Value = row.try_get(1).map_err(bad)?;
    let state: Option<String> = row.try_get(4).map_err(bad)?;
    let version: Option<i64> = row.try_get(5).map_err(bad)?;
    Ok(PolicyCandidate {
        candidate_id: row.try_get(0).map_err(bad)?,
        content: serde_json::from_value(content).map_err(|e| corrupt("ai.policy_candidate", e))?,
        evidence: row.try_get(2).map_err(bad)?,
        proposed_by: row.try_get(3).map_err(bad)?,
        state: match state.as_deref() {
            None => PolicyState::Proposed,
            Some("approved") => PolicyState::Approved,
            Some("rejected") => PolicyState::Rejected,
            Some("revoked") => PolicyState::Revoked,
            Some(other) => return Err(corrupt("ai.policy_event", format!("unknown state {other}"))),
        },
        version: version.map_or(Ok(0), u64::try_from).map_err(|e| corrupt("ai.policy_event", e))?,
        decided_by: row.try_get(6).map_err(bad)?,
        reason: row.try_get(7).map_err(bad)?,
    })
}

impl AiStore {
    /// Propose a rule. It changes nothing until a person approves it. Every cited decision
    /// must exist.
    pub async fn propose_policy(&self, candidate_id: &str, content: &GpuRuleContent, evidence: &[String], proposed_by: &str) -> Result<(), StoreError> {
        check_text("candidate id", candidate_id, 1, 256)?;
        check_text("proposer", proposed_by, 1, 256)?;
        if !content.is_well_formed() {
            return Err(refused("a rule field is empty, too long or zero"));
        }
        let mut evidence = evidence.to_vec();
        evidence.sort();
        evidence.dedup();
        if evidence.is_empty() || evidence.len() > MAX_EVIDENCE {
            return Err(refused(format!("a proposal cites 1 to {MAX_EVIDENCE} decisions")));
        }
        let content = serde_json::to_value(content).map_err(cfa4_store::ext::query_error)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let known: i64 = client
            .query_one("SELECT count(*) FROM ai.decision_record WHERE decision_id = ANY($1)", &[&evidence])
            .await
            .map_err(postgres_error)?
            .try_get(0)
            .map_err(|e| corrupt("ai.decision_record", e))?;
        if usize::try_from(known).ok() != Some(evidence.len()) {
            return Err(refused("a cited decision does not exist"));
        }
        client
            .execute(
                "INSERT INTO ai.policy_candidate (candidate_id, content, evidence, proposed_by) VALUES ($1, $2, $3, $4)",
                &[&candidate_id, &content, &evidence, &proposed_by],
            )
            .await
            .map_err(postgres_error)?;
        Ok(())
    }

    /// Approve, reject or revoke a proposal. `human` must be a person's approving gesture for
    /// this action. Returns the new version of the rules.
    pub async fn decide_policy(&self, candidate_id: &str, action: PolicyAction, human: &HumanDecision) -> Result<u64, StoreError> {
        if satisfy_human_gate(human).map_err(|e| refused(e.to_string()))? != HumanDecisionKind::Approved {
            return Err(refused("the action was not approved by the person"));
        }
        check_text("candidate id", candidate_id, 1, 256)?;
        check_text("approver", &human.decided_by, 1, 256)?;
        check_text("reason", &human.reason, 1, 4096)?;
        check_text("policy version", &human.policy_version, 1, 256)?;
        let (state, from) = match action {
            PolicyAction::Approve => ("approved", PolicyState::Proposed),
            PolicyAction::Reject => ("rejected", PolicyState::Proposed),
            PolicyAction::Revoke => ("revoked", PolicyState::Approved),
        };
        let current = self.policy_candidate(candidate_id).await?.ok_or_else(|| refused("no such proposal"))?;
        if current.state != from {
            return Err(refused(format!("the proposal is {:?}, not {from:?}", current.state)));
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        // The unique indexes refuse a second verdict or revocation that raced past the check.
        let row = client
            .query_one(
                "INSERT INTO ai.policy_event (candidate_id, state, decided_by, reason, policy_version) VALUES ($1, $2, $3, $4, $5) RETURNING event_id",
                &[&candidate_id, &state, &human.decided_by, &human.reason, &human.policy_version],
            )
            .await
            .map_err(postgres_error)?;
        let version: i64 = row.try_get(0).map_err(|e| corrupt("ai.policy_event", e))?;
        u64::try_from(version).map_err(|e| corrupt("ai.policy_event", e))
    }

    pub async fn policy_candidate(&self, candidate_id: &str) -> Result<Option<PolicyCandidate>, StoreError> {
        check_text("candidate id", candidate_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client.query_opt(&format!("{SELECT} WHERE c.candidate_id = $1"), &[&candidate_id]).await.map_err(postgres_error)?;
        row.as_ref().map(candidate).transpose()
    }

    /// Every proposal, by id.
    pub async fn policy_candidates(&self) -> Result<Vec<PolicyCandidate>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client.query(&format!("{SELECT} ORDER BY c.candidate_id LIMIT $1"), &[&MAX_ROWS]).await.map_err(postgres_error)?;
        rows.iter().map(candidate).collect()
    }

    /// The rules in force, for the planner. Rules and version come from one statement, so they
    /// belong together. More rules than one list holds is an error, not a silent cut.
    pub async fn approved_gpu_rules(&self) -> Result<GpuRuleSet, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT v.version, c.candidate_id, c.content FROM (SELECT coalesce(max(event_id), 0) AS version FROM ai.policy_event) v \
                 LEFT JOIN (ai.policy_candidate c JOIN ai.policy_event a ON a.candidate_id = c.candidate_id AND a.state = 'approved' \
                 AND NOT EXISTS (SELECT 1 FROM ai.policy_event r WHERE r.candidate_id = c.candidate_id AND r.state = 'revoked')) ON true \
                 ORDER BY c.candidate_id LIMIT $1",
                &[&(MAX_ROWS + 1)],
            )
            .await
            .map_err(postgres_error)?;
        if i64::try_from(rows.len()).map_or(true, |n| n > MAX_ROWS) {
            return Err(refused("too many approved rules"));
        }
        let bad = |e: tokio_postgres::Error| corrupt("ai.policy_candidate", e);
        let mut set = GpuRuleSet::default();
        for row in &rows {
            let version: i64 = row.try_get(0).map_err(bad)?;
            set.version = u64::try_from(version).map_err(|e| corrupt("ai.policy_event", e))?;
            let id: Option<String> = row.try_get(1).map_err(bad)?;
            let content: Option<serde_json::Value> = row.try_get(2).map_err(bad)?;
            if let (Some(id), Some(content)) = (id, content) {
                set.rules.push(GpuRule { id, content: serde_json::from_value(content).map_err(|e| corrupt("ai.policy_candidate", e))? });
            }
        }
        Ok(set)
    }
}
