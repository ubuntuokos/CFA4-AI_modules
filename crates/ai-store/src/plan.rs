//! Immutable, versioned AHTO execution plans and decision records (plan D9,
//! F3).
//!
//! Both tables are append-only: the database refuses UPDATE and DELETE, so a
//! historical decision can never be rewritten. A new plan revision is a new
//! `(plan_id, plan_version)` row. Inserting the same key again is idempotent
//! only when the stored content is identical; different content under an
//! existing key is refused.

use cfa4_ai_runtime_api::{DecisionRecord, ExecutionPlan};
use cfa4_store::StoreError;
use cfa4_store::ext::{check_text, postgres_error, query_error};
use serde_json::Value;

use super::{AiStore, MAX_ROWS, corrupt};

/// Largest serialized plan or decision record accepted (hostile input).
const MAX_PLAN_BYTES: usize = 256 * 1024;

fn check_document(what: &str, value: &Value) -> Result<(), StoreError> {
    let len = serde_json::to_vec(value).map_err(query_error)?.len();
    if len > MAX_PLAN_BYTES {
        return Err(StoreError::Query { detail: format!("{what} is larger than {MAX_PLAN_BYTES} bytes") });
    }
    Ok(())
}

fn checked_plan_version(version: u32) -> Result<i32, StoreError> {
    if version == 0 {
        return Err(StoreError::Query { detail: "plan version must be at least 1".into() });
    }
    i32::try_from(version).map_err(|_| StoreError::Query { detail: "plan version out of range".into() })
}

fn stored_plan(row: &tokio_postgres::Row) -> Result<ExecutionPlan, StoreError> {
    let value: Value = row.try_get("plan").map_err(|e| corrupt("ai.execution_plan", e))?;
    serde_json::from_value(value).map_err(|e| corrupt("ai.execution_plan", e))
}

fn stored_record(row: &tokio_postgres::Row) -> Result<DecisionRecord, StoreError> {
    let value: Value = row.try_get("record").map_err(|e| corrupt("ai.decision_record", e))?;
    serde_json::from_value(value).map_err(|e| corrupt("ai.decision_record", e))
}

impl AiStore {
    /// Record one revision of an execution plan. The row is append-only; a plan
    /// with the same `(plan_id, plan_version)` is kept as it is (`false`) only
    /// when its content matches exactly. Different content under the same key
    /// is an error: a recorded plan is never rewritten.
    pub async fn put_execution_plan(&self, plan: &ExecutionPlan) -> Result<bool, StoreError> {
        check_text("plan id", &plan.plan_id, 1, 256)?;
        let version = checked_plan_version(plan.plan_version)?;
        let schema_version = i32::try_from(plan.schema_version).map_err(|_| StoreError::Query { detail: "plan schema version out of range".into() })?;
        let doc = serde_json::to_value(plan).map_err(query_error)?;
        check_document("execution plan", &doc)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "INSERT INTO ai.execution_plan (plan_id, plan_version, schema_version, plan) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (plan_id, plan_version) DO NOTHING",
                &[&plan.plan_id, &version, &schema_version, &doc],
            )
            .await
            .map_err(postgres_error)?;
        if n == 1 {
            return Ok(true);
        }
        let existing = client
            .query_opt("SELECT plan FROM ai.execution_plan WHERE plan_id = $1 AND plan_version = $2", &[&plan.plan_id, &version])
            .await
            .map_err(postgres_error)?;
        let existing = existing.ok_or_else(|| StoreError::Query { detail: "execution plan disappeared while inserting".into() })?;
        let stored: Value = existing.try_get("plan").map_err(|e| corrupt("ai.execution_plan", e))?;
        if stored == doc {
            Ok(false)
        } else {
            Err(StoreError::Query {
                detail: format!("execution plan {} version {} is immutable and already recorded with different content", plan.plan_id, plan.plan_version),
            })
        }
    }

    /// One recorded revision of a plan, if it exists.
    pub async fn execution_plan(&self, plan_id: &str, plan_version: u32) -> Result<Option<ExecutionPlan>, StoreError> {
        check_text("plan id", plan_id, 1, 256)?;
        let version = checked_plan_version(plan_version)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client
            .query_opt("SELECT plan FROM ai.execution_plan WHERE plan_id = $1 AND plan_version = $2", &[&plan_id, &version])
            .await
            .map_err(postgres_error)?;
        row.as_ref().map(stored_plan).transpose()
    }

    /// All recorded revisions of a plan, oldest first.
    pub async fn execution_plans(&self, plan_id: &str) -> Result<Vec<ExecutionPlan>, StoreError> {
        check_text("plan id", plan_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query("SELECT plan FROM ai.execution_plan WHERE plan_id = $1 ORDER BY plan_version LIMIT $2", &[&plan_id, &MAX_ROWS])
            .await
            .map_err(postgres_error)?;
        rows.iter().map(stored_plan).collect()
    }

    /// The newest recorded revision of a plan, if any.
    pub async fn latest_execution_plan(&self, plan_id: &str) -> Result<Option<ExecutionPlan>, StoreError> {
        check_text("plan id", plan_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client
            .query_opt("SELECT plan FROM ai.execution_plan WHERE plan_id = $1 ORDER BY plan_version DESC LIMIT 1", &[&plan_id])
            .await
            .map_err(postgres_error)?;
        row.as_ref().map(stored_plan).transpose()
    }

    /// Record a decision. Like a plan, a decision is append-only: a repeated
    /// `decision_id` with identical content is a no-op (`false`), different
    /// content is refused.
    pub async fn put_decision_record(&self, record: &DecisionRecord) -> Result<bool, StoreError> {
        check_text("decision id", &record.decision_id, 1, 256)?;
        check_text("plan id", &record.plan_id, 1, 256)?;
        check_text("chosen backend", &record.chosen_backend, 1, 256)?;
        check_text("decision rationale", &record.rationale, 0, 4096)?;
        let decided_at_ms = i64::try_from(record.timestamp_ms).map_err(|_| StoreError::Query { detail: "decision timestamp out of range".into() })?;
        let doc = serde_json::to_value(record).map_err(query_error)?;
        check_document("decision record", &doc)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "INSERT INTO ai.decision_record (decision_id, plan_id, chosen_backend, record, decided_at_ms) VALUES ($1, $2, $3, $4, $5) \
                 ON CONFLICT (decision_id) DO NOTHING",
                &[&record.decision_id, &record.plan_id, &record.chosen_backend, &doc, &decided_at_ms],
            )
            .await
            .map_err(postgres_error)?;
        if n == 1 {
            return Ok(true);
        }
        let existing =
            client.query_opt("SELECT record FROM ai.decision_record WHERE decision_id = $1", &[&record.decision_id]).await.map_err(postgres_error)?;
        let existing = existing.ok_or_else(|| StoreError::Query { detail: "decision record disappeared while inserting".into() })?;
        let stored: Value = existing.try_get("record").map_err(|e| corrupt("ai.decision_record", e))?;
        if stored == doc {
            Ok(false)
        } else {
            Err(StoreError::Query { detail: format!("decision {} is immutable and already recorded with different content", record.decision_id) })
        }
    }

    /// One recorded decision, if it exists.
    pub async fn decision_record(&self, decision_id: &str) -> Result<Option<DecisionRecord>, StoreError> {
        check_text("decision id", decision_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client.query_opt("SELECT record FROM ai.decision_record WHERE decision_id = $1", &[&decision_id]).await.map_err(postgres_error)?;
        row.as_ref().map(stored_record).transpose()
    }

    /// The decision log of a plan, in decision-time order (then id).
    pub async fn decision_records(&self, plan_id: &str) -> Result<Vec<DecisionRecord>, StoreError> {
        check_text("plan id", plan_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query("SELECT record FROM ai.decision_record WHERE plan_id = $1 ORDER BY decided_at_ms, decision_id LIMIT $2", &[&plan_id, &MAX_ROWS])
            .await
            .map_err(postgres_error)?;
        rows.iter().map(stored_record).collect()
    }

    /// The newest decisions of every plan, latest first (at most `limit`, never more than 1000).
    pub async fn recent_decision_records(&self, limit: u32) -> Result<Vec<DecisionRecord>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query("SELECT record FROM ai.decision_record ORDER BY decided_at_ms DESC, decision_id LIMIT $1", &[&i64::from(limit).min(MAX_ROWS)])
            .await
            .map_err(postgres_error)?;
        rows.iter().map(stored_record).collect()
    }
}
