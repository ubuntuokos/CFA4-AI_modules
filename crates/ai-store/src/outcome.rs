//! What came of a GPU decision (`CFA4-DONOR-UPSTASH-WORKFLOW-001` chapter 8, phase G1).
//!
//! The planner decides; this module only records what the decision was made for, how the
//! execution ended and how it was judged. Both tables are append-only, so a later attempt or a
//! second opinion is a new row. An unknown measurement stays `NULL`, never an estimate.

use std::collections::BTreeMap;

use cfa4_ai_runtime_api::{DecisionRecord, ExecutionPlan, ExecutionReport};
use cfa4_store::StoreError;
use cfa4_store::ext::{check_text, postgres_error};
use serde::Serialize;

use super::{AiStore, MAX_ROWS, corrupt};

/// Longest identifier or label stored in an outcome or review.
const MAX_LABEL: usize = 256;
/// Longest explanation of a review.
const MAX_REASON: usize = 4096;
/// Most resource-snapshot entries of one decision.
const MAX_SNAPSHOT: usize = 64;

fn refused(detail: impl Into<String>) -> StoreError {
    StoreError::Query { detail: detail.into() }
}

/// How sure the planner's resource estimate is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    Low,
    Medium,
}

impl Confidence {
    fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
        }
    }
}

/// For whom and under what a decision was made. It is written into the record's inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionContext {
    pub agent_id: String,
    pub task_id: String,
    /// Set when the task belongs to a durable workflow run.
    pub run_id: Option<String>,
    pub step_id: Option<String>,
    pub policy_version: String,
    pub confidence: Confidence,
    /// SHA-256 of the model's main file, when it is known.
    pub model_hash: Option<String>,
    /// The resources seen when the decision was made, such as free VRAM per device.
    pub snapshot: BTreeMap<String, String>,
}

impl DecisionContext {
    fn apply(&self, record: &mut DecisionRecord) -> Result<(), StoreError> {
        if self.snapshot.is_empty() || self.snapshot.len() > MAX_SNAPSHOT {
            return Err(refused(format!("a decision needs 1 to {MAX_SNAPSHOT} resource snapshot entries")));
        }
        let mut fields = vec![
            ("agent_id".to_owned(), self.agent_id.as_str()),
            ("task_id".to_owned(), self.task_id.as_str()),
            ("policy_version".to_owned(), self.policy_version.as_str()),
            ("confidence".to_owned(), self.confidence.name()),
        ];
        fields.extend(self.model_hash.as_deref().map(|v| ("model_hash".to_owned(), v)));
        fields.extend(self.run_id.as_deref().map(|v| ("run_id".to_owned(), v)));
        fields.extend(self.step_id.as_deref().map(|v| ("step_id".to_owned(), v)));
        fields.extend(self.snapshot.iter().map(|(k, v)| (format!("snapshot.{k}"), v.as_str())));
        for (key, value) in fields {
            check_text(&key, value, 1, MAX_LABEL)?;
            if record.inputs.insert(key.clone(), value.to_owned()).is_some_and(|old| old != value) {
                return Err(refused(format!("decision input {key} is already set to something else")));
            }
        }
        Ok(())
    }
}

/// How an execution ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeStatus {
    Succeeded,
    Failed,
    Cancelled,
}

impl OutcomeStatus {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(name: &str) -> Result<Self, StoreError> {
        match name {
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(corrupt("ai.decision_outcome", format!("unknown status {other}"))),
        }
    }
}

/// The result of one attempt at carrying out a decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DecisionOutcome {
    pub decision_id: String,
    pub attempt: u32,
    pub status: OutcomeStatus,
    /// The stable error code of a failed run; required for a failure.
    pub failure_class: Option<String>,
    pub device: Option<String>,
    pub peak_vram_bytes: Option<u64>,
    pub peak_ram_bytes: Option<u64>,
    pub run_ms: Option<u64>,
    pub load_ms: Option<u64>,
    pub energy_mj: Option<u64>,
    pub estimated_vram_bytes: Option<u64>,
    /// What ran instead of what was asked, as `from -> to: reason`.
    pub fallback: Option<String>,
    pub report_ref: Option<String>,
}

impl DecisionOutcome {
    /// An outcome with no measurement.
    #[must_use]
    pub fn new(decision_id: impl Into<String>, attempt: u32, status: OutcomeStatus) -> Self {
        Self {
            decision_id: decision_id.into(),
            attempt,
            status,
            failure_class: None,
            device: None,
            peak_vram_bytes: None,
            peak_ram_bytes: None,
            run_ms: None,
            load_ms: None,
            energy_mj: None,
            estimated_vram_bytes: None,
            fallback: None,
            report_ref: None,
        }
    }

    /// Take over what a runner measured. A report with an error code is a failure, and a
    /// fallback it names is kept.
    #[must_use]
    pub fn from_report(decision_id: impl Into<String>, attempt: u32, report: &ExecutionReport) -> Self {
        let status = if report.error_code.is_some() { OutcomeStatus::Failed } else { OutcomeStatus::Succeeded };
        let mut outcome = Self::new(decision_id, attempt, status);
        outcome.failure_class = report.error_code.clone();
        outcome.device = report.device_used.as_ref().map(ToString::to_string);
        outcome.peak_vram_bytes = report.peak_vram_bytes;
        outcome.peak_ram_bytes = report.peak_ram_bytes;
        outcome.run_ms = report.inference_ms;
        outcome.load_ms = report.compile_ms;
        outcome.fallback = report.fallback.as_ref().map(|f| format!("{} -> {}: {}", f.from, f.to, f.reason).chars().take(MAX_REASON).collect());
        outcome
    }
}

/// Who judged an outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reviewer {
    Human,
    /// A named automatic check, such as an output verification.
    Check,
}

/// Where a decision is in its life (plan 8.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionState {
    /// Planned, not started.
    Preliminary,
    /// The task runs.
    Final,
    /// There is an outcome.
    Closed,
    Validated,
    Rejected,
}

fn measure(what: &str, value: Option<u64>) -> Result<Option<i64>, StoreError> {
    value.map(|v| i64::try_from(v).map_err(|_| refused(format!("{what} is out of range")))).transpose()
}

fn label(what: &str, value: Option<&str>, max: usize) -> Result<(), StoreError> {
    value.map_or(Ok(()), |v| check_text(what, v, 1, max))
}

impl AiStore {
    /// Record a plan and its decision together with whom it was made for.
    pub async fn record_decision(&self, plan: &ExecutionPlan, mut record: DecisionRecord, context: &DecisionContext) -> Result<DecisionRecord, StoreError> {
        if record.plan_id != plan.plan_id {
            return Err(refused("the decision belongs to another plan"));
        }
        context.apply(&mut record)?;
        check_text("decision rationale", &record.rationale, 1, MAX_REASON)?;
        self.put_execution_plan(plan).await?;
        self.put_decision_record(&record).await?;
        Ok(record)
    }

    /// Add the outcome of one attempt. The same outcome again is a no-op (`false`); a different
    /// one for the same attempt is refused.
    pub async fn put_decision_outcome(&self, outcome: &DecisionOutcome) -> Result<bool, StoreError> {
        check_text("decision id", &outcome.decision_id, 1, MAX_LABEL)?;
        if (outcome.status == OutcomeStatus::Failed) != outcome.failure_class.is_some() {
            return Err(refused("a failure needs a failure class, and only a failure has one"));
        }
        label("failure class", outcome.failure_class.as_deref(), MAX_LABEL)?;
        label("device", outcome.device.as_deref(), MAX_LABEL)?;
        label("fallback", outcome.fallback.as_deref(), MAX_REASON)?;
        label("report reference", outcome.report_ref.as_deref(), MAX_REASON)?;
        let attempt = i32::try_from(outcome.attempt).ok().filter(|a| *a >= 1).ok_or_else(|| refused("attempt out of range"))?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "INSERT INTO ai.decision_outcome (decision_id, attempt, status, failure_class, device, peak_vram_bytes, peak_ram_bytes, run_ms, \
                 load_ms, energy_mj, estimated_vram_bytes, fallback, report_ref) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) \
                 ON CONFLICT (decision_id, attempt) DO NOTHING",
                &[
                    &outcome.decision_id,
                    &attempt,
                    &outcome.status.name(),
                    &outcome.failure_class,
                    &outcome.device,
                    &measure("peak VRAM", outcome.peak_vram_bytes)?,
                    &measure("peak RAM", outcome.peak_ram_bytes)?,
                    &measure("run time", outcome.run_ms)?,
                    &measure("load time", outcome.load_ms)?,
                    &measure("energy", outcome.energy_mj)?,
                    &measure("estimated VRAM", outcome.estimated_vram_bytes)?,
                    &outcome.fallback,
                    &outcome.report_ref,
                ],
            )
            .await
            .map_err(postgres_error)?;
        if n == 1 {
            return Ok(true);
        }
        let stored = self.decision_outcomes(&outcome.decision_id).await?;
        if stored.iter().any(|o| o == outcome) {
            Ok(false)
        } else {
            Err(refused(format!("attempt {} of decision {} already has another outcome", outcome.attempt, outcome.decision_id)))
        }
    }

    /// The outcomes of a decision, by attempt.
    pub async fn decision_outcomes(&self, decision_id: &str) -> Result<Vec<DecisionOutcome>, StoreError> {
        check_text("decision id", decision_id, 1, MAX_LABEL)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT attempt, status, failure_class, device, peak_vram_bytes, peak_ram_bytes, run_ms, load_ms, energy_mj, estimated_vram_bytes, \
                 fallback, report_ref FROM ai.decision_outcome WHERE decision_id = $1 ORDER BY attempt LIMIT $2",
                &[&decision_id, &MAX_ROWS],
            )
            .await
            .map_err(postgres_error)?;
        rows.iter()
            .map(|row| {
                let bad = |e: tokio_postgres::Error| corrupt("ai.decision_outcome", e);
                let number = |index: usize| -> Result<Option<u64>, StoreError> {
                    let value: Option<i64> = row.try_get(index).map_err(bad)?;
                    value.map(|v| u64::try_from(v).map_err(|e| corrupt("ai.decision_outcome", e))).transpose()
                };
                let attempt: i32 = row.try_get(0).map_err(bad)?;
                let status: String = row.try_get(1).map_err(bad)?;
                Ok(DecisionOutcome {
                    decision_id: decision_id.to_owned(),
                    attempt: u32::try_from(attempt).map_err(|e| corrupt("ai.decision_outcome", e))?,
                    status: OutcomeStatus::parse(&status)?,
                    failure_class: row.try_get(2).map_err(bad)?,
                    device: row.try_get(3).map_err(bad)?,
                    peak_vram_bytes: number(4)?,
                    peak_ram_bytes: number(5)?,
                    run_ms: number(6)?,
                    load_ms: number(7)?,
                    energy_mj: number(8)?,
                    estimated_vram_bytes: number(9)?,
                    fallback: row.try_get(10).map_err(bad)?,
                    report_ref: row.try_get(11).map_err(bad)?,
                })
            })
            .collect()
    }

    /// Give the newest decision of every ended task or AI job that has none an outcome, after a
    /// crash lost the report. Returns how many were added. Nothing is measured after the fact.
    pub async fn reconcile_decision_outcomes(&self) -> Result<u64, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        client
            .execute(
                "INSERT INTO ai.decision_outcome (decision_id, attempt, status, failure_class, report_ref) \
                 SELECT d.decision_id, 1, t.state, CASE WHEN t.state = 'failed' THEN 'UNREPORTED' END, 'reconciled' \
                 FROM (SELECT DISTINCT ON (record->'inputs'->>'task_id') decision_id, record->'inputs'->>'task_id' AS task_id \
                       FROM ai.decision_record WHERE record->'inputs' ? 'task_id' \
                       ORDER BY record->'inputs'->>'task_id', decided_at_ms DESC, decision_id DESC) d \
                 JOIN (SELECT id AS task_id, state FROM tasks.task WHERE state IN ('succeeded', 'failed', 'cancelled') \
                       UNION SELECT task_id, phase FROM ai.job WHERE phase IN ('succeeded', 'failed', 'cancelled')) t ON t.task_id = d.task_id \
                 WHERE NOT EXISTS (SELECT 1 FROM ai.decision_outcome o WHERE o.decision_id = d.decision_id) \
                 ON CONFLICT (decision_id, attempt) DO NOTHING",
                &[],
            )
            .await
            .map_err(postgres_error)
    }

    /// Judge a closed decision. A decision can be validated only when its newest attempt
    /// succeeded. A later review supersedes an earlier one; neither is removed.
    pub async fn review_decision(&self, decision_id: &str, accepted: bool, reviewer: Reviewer, by: &str, reason: &str) -> Result<(), StoreError> {
        check_text("decision id", decision_id, 1, MAX_LABEL)?;
        check_text("reviewer", by, 1, MAX_LABEL)?;
        check_text("review reason", reason, 1, MAX_REASON)?;
        let newest = self.decision_outcomes(decision_id).await?.pop().ok_or_else(|| refused("a decision without an outcome cannot be judged"))?;
        if accepted && newest.status != OutcomeStatus::Succeeded {
            return Err(refused("only a successful execution can be validated"));
        }
        let verdict = if accepted { "validated" } else { "rejected" };
        let kind = match reviewer {
            Reviewer::Human => "human",
            Reviewer::Check => "check",
        };
        let client = cfa4_store::ext::client(&self.store).await?;
        client
            .execute(
                "INSERT INTO ai.decision_review (decision_id, verdict, reviewer_kind, reviewed_by, reason) VALUES ($1, $2, $3, $4, $5)",
                &[&decision_id, &verdict, &kind, &by, &reason],
            )
            .await
            .map_err(postgres_error)?;
        Ok(())
    }

    /// Where a recorded decision is in its life; `None` for an unknown decision.
    pub async fn decision_state(&self, decision_id: &str) -> Result<Option<DecisionState>, StoreError> {
        check_text("decision id", decision_id, 1, MAX_LABEL)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client
            .query_opt(
                "SELECT (SELECT verdict FROM ai.decision_review v WHERE v.decision_id = d.decision_id ORDER BY review_id DESC LIMIT 1), \
                        EXISTS (SELECT 1 FROM ai.decision_outcome o WHERE o.decision_id = d.decision_id), \
                        EXISTS (SELECT 1 FROM tasks.task t WHERE t.id = d.record->'inputs'->>'task_id' AND t.state IN ('running', 'paused')) \
                 FROM ai.decision_record d WHERE d.decision_id = $1",
                &[&decision_id],
            )
            .await
            .map_err(postgres_error)?;
        let Some(row) = row else { return Ok(None) };
        let bad = |e: tokio_postgres::Error| corrupt("ai.decision_review", e);
        let verdict: Option<String> = row.try_get(0).map_err(bad)?;
        let closed: bool = row.try_get(1).map_err(bad)?;
        let running: bool = row.try_get(2).map_err(bad)?;
        Ok(Some(match verdict.as_deref() {
            Some("validated") => DecisionState::Validated,
            Some(_) => DecisionState::Rejected,
            None if closed => DecisionState::Closed,
            None if running => DecisionState::Final,
            None => DecisionState::Preliminary,
        }))
    }
}
