//! The `train` schema (TR-F1): jobs, runs, parameter history, the checkpoint ledger, adapters and
//! provenance of local training (CFA4-AI-MODEL-TRAINING-001 section 6).
//!
//! Weights, checkpoints and datasets are files; the rows keep paths, SHA-256 values and state. A
//! checkpoint is recorded as not valid and becomes valid only through [`TrainStore::mark_checkpoint_valid`],
//! which the caller calls after the core committed it on disk. Ids are UUIDs chosen by the caller
//! (UUIDv7 by convention); times are `timestamptz` in the database and UTC milliseconds here.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::path::PathBuf;

use cfa4_ai_train::Checkpoint;
use cfa4_store::ext::{check_sha256, check_text, check_uuid};
use cfa4_store::{Store, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::Row;

const MAX_PARAMS_BYTES: usize = 256 * 1024;
const JOB_KINDS: [&str; 6] = ["pretrain", "sft", "lora", "preference", "rl", "evaluation"];
const RUN_STATES: [&str; 5] = ["running", "paused", "stopped", "completed", "failed"];
const SUBJECTS: [&str; 3] = ["base_model", "dataset", "tokenizer"];

fn one_of(field: &str, value: &str, allowed: &[&str]) -> Result<(), StoreError> {
    if allowed.contains(&value) { Ok(()) } else { Err(StoreError::Query { detail: format!("{field} `{value}` is not one of {allowed:?}") }) }
}

fn bound_json(field: &str, value: &Value) -> Result<(), StoreError> {
    if serde_json::to_vec(value).map_err(cfa4_store::ext::query_error)?.len() > MAX_PARAMS_BYTES {
        return Err(StoreError::Query { detail: format!("{field} is larger than {MAX_PARAMS_BYTES} bytes") });
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewJob {
    pub id: String,
    /// The `cfa4-tasks` task of this job (one training job per task).
    pub task_id: String,
    pub kind: String,
    pub title: String,
    /// SHA-256 of the base model (`ai.model`), when the job starts from one.
    pub base_model_sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub task_id: String,
    pub kind: String,
    pub title: String,
    pub base_model_sha256: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub job_id: String,
    pub seq: i32,
    pub state: String,
    pub seed: i64,
    pub resumed_from: Option<String>,
    pub last_step: i64,
    pub detail: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
}

/// A checkpoint as the ledger keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointRow {
    pub id: String,
    pub run_id: String,
    pub step: i64,
    pub path: String,
    pub sha256: String,
    pub size_bytes: i64,
    pub optimizer_path: Option<String>,
    pub optimizer_sha256: Option<String>,
    pub valid: bool,
}

impl CheckpointRow {
    /// The core's view of this row, to resume from it (the core verifies the SHA-256 again).
    pub fn to_checkpoint(&self) -> Result<Checkpoint, StoreError> {
        let step = u64::try_from(self.step).map_err(|_| StoreError::Query { detail: "negative step".into() })?;
        let size_bytes = u64::try_from(self.size_bytes).map_err(|_| StoreError::Query { detail: "negative size".into() })?;
        Ok(Checkpoint {
            step,
            weights_path: PathBuf::from(&self.path),
            weights_sha256: self.sha256.clone(),
            size_bytes,
            optimizer_path: self.optimizer_path.as_ref().map(PathBuf::from),
            optimizer_sha256: self.optimizer_sha256.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAdapter {
    pub id: String,
    pub job_id: String,
    pub base_model_sha256: String,
    pub version: i32,
    pub path: String,
    pub sha256: String,
    pub config: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewProvenance {
    pub id: String,
    pub job_id: String,
    pub subject: String,
    pub name: String,
    pub source: String,
    pub license: String,
    pub sha256: Option<String>,
}

pub struct TrainStore {
    store: Store,
}

const JOB_COLS: &str = "id::text AS id, task_id, kind, title, base_model_sha256, (extract(epoch from created_at) * 1000)::bigint AS created_ms";
const RUN_COLS: &str = "id::text AS id, job_id::text AS job_id, seq, state, seed, resumed_from::text AS resumed_from, last_step, detail, \
     (extract(epoch from started_at) * 1000)::bigint AS started_ms, (extract(epoch from ended_at) * 1000)::bigint AS ended_ms";

fn db(e: tokio_postgres::Error) -> StoreError {
    cfa4_store::ext::postgres_error(e)
}

fn job_from(row: &Row) -> Result<Job, StoreError> {
    Ok(Job {
        id: row.try_get("id").map_err(db)?,
        task_id: row.try_get("task_id").map_err(db)?,
        kind: row.try_get("kind").map_err(db)?,
        title: row.try_get("title").map_err(db)?,
        base_model_sha256: row.try_get("base_model_sha256").map_err(db)?,
        created_at: row.try_get("created_ms").map_err(db)?,
    })
}

fn run_from(row: &Row) -> Result<Run, StoreError> {
    Ok(Run {
        id: row.try_get("id").map_err(db)?,
        job_id: row.try_get("job_id").map_err(db)?,
        seq: row.try_get("seq").map_err(db)?,
        state: row.try_get("state").map_err(db)?,
        seed: row.try_get("seed").map_err(db)?,
        resumed_from: row.try_get("resumed_from").map_err(db)?,
        last_step: row.try_get("last_step").map_err(db)?,
        detail: row.try_get("detail").map_err(db)?,
        started_at: row.try_get("started_ms").map_err(db)?,
        ended_at: row.try_get("ended_ms").map_err(db)?,
    })
}

fn checkpoint_from(row: &Row) -> Result<CheckpointRow, StoreError> {
    Ok(CheckpointRow {
        id: row.try_get("id").map_err(db)?,
        run_id: row.try_get("run_id").map_err(db)?,
        step: row.try_get("step").map_err(db)?,
        path: row.try_get("path").map_err(db)?,
        sha256: row.try_get("sha256").map_err(db)?,
        size_bytes: row.try_get("size_bytes").map_err(db)?,
        optimizer_path: row.try_get("optimizer_path").map_err(db)?,
        optimizer_sha256: row.try_get("optimizer_sha256").map_err(db)?,
        valid: row.try_get("valid").map_err(db)?,
    })
}

impl TrainStore {
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    /// Create the job of a task, or update its title and base model (one job per task).
    pub async fn put_job(&self, new: &NewJob) -> Result<Job, StoreError> {
        check_uuid("job id", &new.id)?;
        check_text("task id", &new.task_id, 1, 256)?;
        one_of("kind", &new.kind, &JOB_KINDS)?;
        check_text("title", &new.title, 1, 256)?;
        if let Some(sha) = &new.base_model_sha256 {
            check_sha256("base model sha256", sha)?;
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        let sql = format!(
            "INSERT INTO train.job (id, task_id, kind, title, base_model_sha256) VALUES ($1::text::uuid, $2, $3, $4, $5) \
             ON CONFLICT (task_id) DO UPDATE SET title = EXCLUDED.title, base_model_sha256 = EXCLUDED.base_model_sha256, updated_at = now() \
             RETURNING {JOB_COLS}"
        );
        let row = client.query_one(&sql, &[&new.id, &new.task_id, &new.kind, &new.title, &new.base_model_sha256]).await.map_err(db)?;
        job_from(&row)
    }

    pub async fn job_for_task(&self, task_id: &str) -> Result<Option<Job>, StoreError> {
        check_text("task id", task_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client.query_opt(&format!("SELECT {JOB_COLS} FROM train.job WHERE task_id = $1"), &[&task_id]).await.map_err(db)?;
        row.as_ref().map(job_from).transpose()
    }

    /// Append a parameter set. The first one is the `original`; every later one is `adjusted` and
    /// needs a reason, so no configuration changes silently (plan section 2, rule 9).
    pub async fn add_config(&self, id: &str, job_id: &str, params: &Value, reason: &str) -> Result<i32, StoreError> {
        check_uuid("config id", id)?;
        check_uuid("job id", job_id)?;
        check_text("reason", reason, 0, 4096)?;
        bound_json("params", params)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let seq: i32 = client
            .query_one("SELECT COALESCE(MAX(seq) + 1, 0) FROM train.config WHERE job_id = $1::text::uuid", &[&job_id])
            .await
            .map_err(db)?
            .try_get(0)
            .map_err(db)?;
        if seq > 0 && reason.is_empty() {
            return Err(StoreError::Query { detail: "an adjusted configuration needs a reason".into() });
        }
        let variant = if seq == 0 { "original" } else { "adjusted" };
        client
            .execute(
                "INSERT INTO train.config (id, job_id, seq, variant, params, reason) VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5, $6)",
                &[&id, &job_id, &seq, &variant, params, &reason],
            )
            .await
            .map_err(db)?;
        Ok(seq)
    }

    /// Start a run of a job; `resumed_from` is the run whose checkpoint this one continues.
    pub async fn start_run(&self, id: &str, job_id: &str, seed: i64, resumed_from: Option<&str>) -> Result<Run, StoreError> {
        check_uuid("run id", id)?;
        check_uuid("job id", job_id)?;
        if let Some(r) = resumed_from {
            check_uuid("resumed_from", r)?;
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        let sql = format!(
            "INSERT INTO train.run (id, job_id, seq, state, seed, resumed_from) \
             SELECT $1::text::uuid, $2::text::uuid, COALESCE(MAX(seq) + 1, 0), 'running', $3, $4::text::uuid FROM train.run WHERE job_id = $2::text::uuid \
             RETURNING {RUN_COLS}"
        );
        let row = client.query_one(&sql, &[&id, &job_id, &seed, &resumed_from]).await.map_err(db)?;
        run_from(&row)
    }

    /// Record the run's state and last step. A state other than `running` ends the run.
    pub async fn set_run_state(&self, run_id: &str, state: &str, last_step: i64, detail: &str) -> Result<bool, StoreError> {
        check_uuid("run id", run_id)?;
        one_of("state", state, &RUN_STATES)?;
        check_text("detail", detail, 0, 4096)?;
        if last_step < 0 {
            return Err(StoreError::Query { detail: "negative step".into() });
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "UPDATE train.run SET state = $2, last_step = GREATEST(last_step, $3), detail = $4, \
                 ended_at = CASE WHEN $2 = 'running' THEN NULL ELSE now() END WHERE id = $1::text::uuid",
                &[&run_id, &state, &last_step, &detail],
            )
            .await
            .map_err(db)?;
        Ok(n == 1)
    }

    pub async fn run(&self, run_id: &str) -> Result<Option<Run>, StoreError> {
        check_uuid("run id", run_id)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client.query_opt(&format!("SELECT {RUN_COLS} FROM train.run WHERE id = $1::text::uuid"), &[&run_id]).await.map_err(db)?;
        row.as_ref().map(run_from).transpose()
    }

    /// Record a checkpoint the core committed on disk. It is stored as not valid; the caller marks
    /// it valid with [`Self::mark_checkpoint_valid`] once the files were verified.
    pub async fn record_checkpoint(&self, id: &str, run_id: &str, c: &Checkpoint) -> Result<(), StoreError> {
        check_uuid("checkpoint id", id)?;
        check_uuid("run id", run_id)?;
        check_sha256("weights sha256", &c.weights_sha256)?;
        let path = c.weights_path.to_str().ok_or_else(|| StoreError::Query { detail: "path is not UTF-8".into() })?;
        check_text("path", path, 1, 4096)?;
        let optimizer_path = c
            .optimizer_path
            .as_ref()
            .map(|p| p.to_str().map(str::to_owned).ok_or_else(|| StoreError::Query { detail: "path is not UTF-8".into() }))
            .transpose()?;
        if let Some(sha) = &c.optimizer_sha256 {
            check_sha256("optimizer sha256", sha)?;
        }
        let step = i64::try_from(c.step).map_err(|_| StoreError::Query { detail: "step too large".into() })?;
        let size = i64::try_from(c.size_bytes).map_err(|_| StoreError::Query { detail: "size too large".into() })?;
        let client = cfa4_store::ext::client(&self.store).await?;
        client
            .execute(
                "INSERT INTO train.checkpoint (id, run_id, step, path, sha256, size_bytes, optimizer_path, optimizer_sha256) \
                 VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5, $6, $7, $8)",
                &[&id, &run_id, &step, &path, &c.weights_sha256, &size, &optimizer_path, &c.optimizer_sha256],
            )
            .await
            .map_err(db)?;
        Ok(())
    }

    /// Mark a recorded checkpoint valid (its atomic save was verified). `false`: no such row.
    pub async fn mark_checkpoint_valid(&self, id: &str) -> Result<bool, StoreError> {
        check_uuid("checkpoint id", id)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        Ok(client.execute("UPDATE train.checkpoint SET valid = true WHERE id = $1::text::uuid", &[&id]).await.map_err(db)? == 1)
    }

    /// The newest valid checkpoint of a job across all its runs, to resume from.
    pub async fn latest_valid_checkpoint(&self, job_id: &str) -> Result<Option<CheckpointRow>, StoreError> {
        check_uuid("job id", job_id)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let sql = "SELECT c.id::text AS id, c.run_id::text AS run_id, c.step, c.path, c.sha256, c.size_bytes, c.optimizer_path, c.optimizer_sha256, c.valid \
             FROM train.checkpoint c JOIN train.run r ON r.id = c.run_id WHERE r.job_id = $1::text::uuid AND c.valid \
             ORDER BY c.step DESC, r.seq DESC LIMIT 1";
        let row = client.query_opt(sql, &[&job_id]).await.map_err(db)?;
        row.as_ref().map(checkpoint_from).transpose()
    }

    /// Register a trained adapter (its base model is named by SHA-256; the adapter is not active).
    pub async fn put_adapter(&self, new: &NewAdapter) -> Result<(), StoreError> {
        check_uuid("adapter id", &new.id)?;
        check_uuid("job id", &new.job_id)?;
        check_sha256("base model sha256", &new.base_model_sha256)?;
        check_sha256("adapter sha256", &new.sha256)?;
        check_text("path", &new.path, 1, 4096)?;
        if new.version < 1 {
            return Err(StoreError::Query { detail: "adapter version starts at 1".into() });
        }
        bound_json("adapter config", &new.config)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        client
            .execute(
                "INSERT INTO train.adapter (id, job_id, base_model_sha256, version, path, sha256, config) VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5, $6, $7)",
                &[&new.id, &new.job_id, &new.base_model_sha256, &new.version, &new.path, &new.sha256, &new.config],
            )
            .await
            .map_err(db)?;
        Ok(())
    }

    /// Record where a base model, dataset or tokenizer came from and under which terms. This
    /// records and never blocks (D3).
    pub async fn add_provenance(&self, new: &NewProvenance) -> Result<(), StoreError> {
        check_uuid("provenance id", &new.id)?;
        check_uuid("job id", &new.job_id)?;
        one_of("subject", &new.subject, &SUBJECTS)?;
        check_text("name", &new.name, 1, 256)?;
        check_text("source", &new.source, 0, 1024)?;
        check_text("license", &new.license, 0, 256)?;
        if let Some(sha) = &new.sha256 {
            check_sha256("sha256", sha)?;
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        client
            .execute(
                "INSERT INTO train.provenance (id, job_id, subject, name, source, license, sha256) VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5, $6, $7)",
                &[&new.id, &new.job_id, &new.subject, &new.name, &new.source, &new.license, &new.sha256],
            )
            .await
            .map_err(db)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
