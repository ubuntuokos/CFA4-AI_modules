//! What a person reads in the decision registry (`CFA4-DONOR-UPSTASH-WORKFLOW-001` 9.1): pages of
//! decisions, newest first, and one decision with what came of it. Read only.

use cfa4_ai_runtime_api::DecisionRecord;
use cfa4_store::StoreError;
use cfa4_store::ext::{check_text, postgres_error};
use serde::Serialize;

use super::{AiStore, DecisionOutcome, DecisionState, corrupt};

/// Most decisions in one page.
const MAX_PAGE: i64 = 100;
/// Most reviews shown for one decision; the newest are kept.
const MAX_REVIEWS: i64 = 100;

/// One line of the decision list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DecisionSummary {
    pub decision_id: String,
    pub decided_at_ms: u64,
    pub chosen_backend: String,
    pub task: Option<String>,
    pub agent_id: Option<String>,
    pub device_id: Option<String>,
    pub state: DecisionState,
    /// The status of the newest attempt, if any has ended.
    pub outcome: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DecisionPage {
    pub decisions: Vec<DecisionSummary>,
    /// Pass it as `before` to get the next, older page; `None` at the end.
    pub next: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReviewEntry {
    pub verdict: String,
    pub reviewer_kind: String,
    pub reviewed_by: String,
    pub reason: String,
}

/// One decision with its reasons, attempts and judgements.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DecisionDetail {
    pub record: DecisionRecord,
    pub state: DecisionState,
    /// By attempt.
    pub outcomes: Vec<DecisionOutcome>,
    /// Oldest first.
    pub reviews: Vec<ReviewEntry>,
}

const LIST: &str = "SELECT d.decision_id, d.decided_at_ms, d.record->>'chosen_backend', d.record->'inputs'->>'task', d.record->'inputs'->>'agent_id', \
    d.record->'inputs'->>'device_id', \
    (SELECT status FROM ai.decision_outcome o WHERE o.decision_id = d.decision_id ORDER BY attempt DESC LIMIT 1) \
    FROM ai.decision_record d \
    WHERE $1::text IS NULL OR (d.decided_at_ms, d.decision_id) < (SELECT b.decided_at_ms, b.decision_id FROM ai.decision_record b WHERE b.decision_id = $1) \
    ORDER BY d.decided_at_ms DESC, d.decision_id DESC LIMIT $2";

impl AiStore {
    /// Up to `limit` decisions (at most 100) older than `before`, newest first. An unknown
    /// `before` gives an empty page.
    pub async fn decision_page(&self, before: Option<&str>, limit: u32) -> Result<DecisionPage, StoreError> {
        if let Some(id) = before {
            check_text("decision id", id, 1, 256)?;
        }
        let limit = i64::from(limit).clamp(1, MAX_PAGE);
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client.query(LIST, &[&before, &(limit + 1)]).await.map_err(postgres_error)?;
        drop(client);
        let more = i64::try_from(rows.len()).map_or(true, |n| n > limit);
        let mut decisions = Vec::new();
        for row in rows.iter().take(usize::try_from(limit).unwrap_or(0)) {
            let bad = |e: tokio_postgres::Error| corrupt("ai.decision_record", e);
            let decision_id: String = row.try_get(0).map_err(bad)?;
            let at: i64 = row.try_get(1).map_err(bad)?;
            let state = self.decision_state(&decision_id).await?.unwrap_or(DecisionState::Preliminary);
            decisions.push(DecisionSummary {
                decided_at_ms: u64::try_from(at).map_err(|e| corrupt("ai.decision_record", e))?,
                chosen_backend: row.try_get::<_, Option<String>>(2).map_err(bad)?.unwrap_or_default(),
                task: row.try_get(3).map_err(bad)?,
                agent_id: row.try_get(4).map_err(bad)?,
                device_id: row.try_get(5).map_err(bad)?,
                outcome: row.try_get(6).map_err(bad)?,
                decision_id,
                state,
            });
        }
        let next = if more { decisions.last().map(|d| d.decision_id.clone()) } else { None };
        Ok(DecisionPage { decisions, next })
    }

    /// `None` for an unknown decision.
    pub async fn decision_detail(&self, decision_id: &str) -> Result<Option<DecisionDetail>, StoreError> {
        check_text("decision id", decision_id, 1, 256)?;
        let Some(state) = self.decision_state(decision_id).await? else { return Ok(None) };
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client.query_opt("SELECT record FROM ai.decision_record WHERE decision_id = $1", &[&decision_id]).await.map_err(postgres_error)?;
        let Some(row) = row else { return Ok(None) };
        let doc: serde_json::Value = row.try_get(0).map_err(|e| corrupt("ai.decision_record", e))?;
        let record = serde_json::from_value(doc).map_err(|e| corrupt("ai.decision_record", e))?;
        let rows = client
            .query(
                "SELECT verdict, reviewer_kind, reviewed_by, reason FROM \
                 (SELECT * FROM ai.decision_review WHERE decision_id = $1 ORDER BY review_id DESC LIMIT $2) newest ORDER BY review_id",
                &[&decision_id, &MAX_REVIEWS],
            )
            .await
            .map_err(postgres_error)?;
        drop(client);
        let reviews = rows
            .iter()
            .map(|row| {
                let text = |index: usize| -> Result<String, StoreError> { row.try_get(index).map_err(|e| corrupt("ai.decision_review", e)) };
                Ok(ReviewEntry { verdict: text(0)?, reviewer_kind: text(1)?, reviewed_by: text(2)?, reason: text(3)? })
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        let outcomes = self.decision_outcomes(decision_id).await?;
        Ok(Some(DecisionDetail { record, state, outcomes, reviews }))
    }
}
