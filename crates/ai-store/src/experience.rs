//! What earlier executions showed, grouped by hardware, driver, backend, model and precision
//! (`CFA4-DONOR-UPSTASH-WORKFLOW-001` 8.3). It is a view over the decisions, so every row names
//! the decisions it came from. It warns; it never changes what the planner chooses.

use std::collections::BTreeMap;

use cfa4_ai_runtime_api::DecisionRecord;
use cfa4_store::StoreError;
use cfa4_store::ext::postgres_error;
use serde::Serialize;

use super::{AiStore, MAX_ROWS, corrupt};

/// The finished attempts of one combination. An unknown measurement stays `None`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Experience {
    pub device_fingerprint: Option<String>,
    pub driver_version: Option<String>,
    /// `id@version` of the backend.
    pub technology: Option<String>,
    pub model_hash: Option<String>,
    pub precision: Option<String>,
    pub runs: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub failure_classes: Vec<String>,
    pub max_peak_vram_bytes: Option<u64>,
    pub mean_run_ms: Option<u64>,
    /// Measured peak minus estimate; positive means the estimate was too low.
    pub mean_vram_estimate_gap_bytes: Option<i64>,
    /// The newest decisions behind this row, at most 32.
    pub decision_ids: Vec<String>,
}

impl Experience {
    /// Whether this row is about the combination a decision chose.
    fn is_about(&self, inputs: &BTreeMap<String, String>) -> bool {
        [
            ("device_fingerprint", &self.device_fingerprint),
            ("driver_version", &self.driver_version),
            ("technology", &self.technology),
            ("model_hash", &self.model_hash),
            ("precision", &self.precision),
        ]
        .into_iter()
        .all(|(key, value)| inputs.get(key) == value.as_ref())
    }
}

impl AiStore {
    /// The experience rows, the ones with most runs first.
    pub async fn experience(&self) -> Result<Vec<Experience>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT device_fingerprint, driver_version, technology, model_hash, precision, runs, succeeded, failed, failure_classes, \
                 max_peak_vram_bytes, mean_run_ms, mean_vram_estimate_gap_bytes, decision_ids FROM ai.decision_experience \
                 ORDER BY runs DESC, device_fingerprint, driver_version, technology, model_hash, precision LIMIT $1",
                &[&MAX_ROWS],
            )
            .await
            .map_err(postgres_error)?;
        rows.iter()
            .map(|row| {
                let bad = |e: tokio_postgres::Error| corrupt("ai.decision_experience", e);
                let count = |index: usize| -> Result<u64, StoreError> {
                    let value: i64 = row.try_get(index).map_err(bad)?;
                    u64::try_from(value).map_err(|e| corrupt("ai.decision_experience", e))
                };
                let measure = |index: usize| -> Result<Option<u64>, StoreError> {
                    let value: Option<i64> = row.try_get(index).map_err(bad)?;
                    value.map(|v| u64::try_from(v).map_err(|e| corrupt("ai.decision_experience", e))).transpose()
                };
                Ok(Experience {
                    device_fingerprint: row.try_get(0).map_err(bad)?,
                    driver_version: row.try_get(1).map_err(bad)?,
                    technology: row.try_get(2).map_err(bad)?,
                    model_hash: row.try_get(3).map_err(bad)?,
                    precision: row.try_get(4).map_err(bad)?,
                    runs: count(5)?,
                    succeeded: count(6)?,
                    failed: count(7)?,
                    failure_classes: row.try_get(8).map_err(bad)?,
                    max_peak_vram_bytes: measure(9)?,
                    mean_run_ms: measure(10)?,
                    mean_vram_estimate_gap_bytes: row.try_get(11).map_err(bad)?,
                    decision_ids: row.try_get(12).map_err(bad)?,
                })
            })
            .collect()
    }

    /// Warnings for a decision that has just been made: what failed before with the same
    /// combination. The decision itself is not touched.
    pub async fn experience_warnings(&self, record: &DecisionRecord) -> Result<Vec<String>, StoreError> {
        Ok(self
            .experience()
            .await?
            .iter()
            .filter(|row| row.failed > 0 && row.is_about(&record.inputs))
            .map(|row| format!("this combination failed in {} of {} earlier runs: {}", row.failed, row.runs, row.failure_classes.join(", ")))
            .collect())
    }
}
