//! Where a generated or processed audio file came from (`ai.audio_job_provenance`, ADR 0025;
//! CFA4-AUDIO-LAYER-MASTER-PLAN-001 7.2 and 8). One row per AI job, written when the job ends.
//! Files are referred to by id and hash, never stored.

use cfa4_store::StoreError;
use cfa4_store::ext::{check_sha256, check_text, check_uuid};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::Row;

use crate::{AiStore, check_doc, corrupt};

/// The origin of one audio result. `None` means there is none (TTS has no source) or it is unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioProvenance {
    /// `ai.job.id`.
    pub job_id: String,
    pub source_media_id: Option<String>,
    pub source_sha256: Option<String>,
    pub output_media_id: Option<String>,
    pub output_sha256: Option<String>,
    /// `ai.model.id`; `None` once the model's row is gone (`model_version` stays).
    pub model_id: Option<String>,
    pub model_version: String,
    pub runtime_version: String,
    pub backend: String,
    pub params: Value,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
}

const COLS: &str = "job_id::text, source_media_id, source_sha256, output_media_id, output_sha256, model_id::text, \
    model_version, runtime_version, backend, params_json, sample_rate, channels";

impl AudioProvenance {
    fn check(&self) -> Result<(), StoreError> {
        check_uuid("job id", &self.job_id)?;
        if let Some(id) = &self.model_id {
            check_uuid("model id", id)?;
        }
        for media in [&self.source_media_id, &self.output_media_id].into_iter().flatten() {
            check_text("media id", media, 1, 4096)?;
        }
        for sha in [&self.source_sha256, &self.output_sha256].into_iter().flatten() {
            check_sha256("media sha256", sha)?;
        }
        check_text("model version", &self.model_version, 0, 128)?;
        check_text("runtime version", &self.runtime_version, 1, 128)?;
        check_text("backend", &self.backend, 1, 64)?;
        check_doc("audio parameters", &self.params)
    }
}

fn from_row(row: &Row) -> Result<AudioProvenance, StoreError> {
    let get = |e: tokio_postgres::Error| corrupt("ai.audio_job_provenance", e);
    let sample_rate: Option<i32> = row.try_get("sample_rate").map_err(get)?;
    let channels: Option<i32> = row.try_get("channels").map_err(get)?;
    Ok(AudioProvenance {
        job_id: row.try_get("job_id").map_err(get)?,
        source_media_id: row.try_get("source_media_id").map_err(get)?,
        source_sha256: row.try_get("source_sha256").map_err(get)?,
        output_media_id: row.try_get("output_media_id").map_err(get)?,
        output_sha256: row.try_get("output_sha256").map_err(get)?,
        model_id: row.try_get("model_id").map_err(get)?,
        model_version: row.try_get("model_version").map_err(get)?,
        runtime_version: row.try_get("runtime_version").map_err(get)?,
        backend: row.try_get("backend").map_err(get)?,
        params: row.try_get("params_json").map_err(get)?,
        sample_rate: sample_rate.map(u32::try_from).transpose().map_err(|e| corrupt("ai.audio_job_provenance", e))?,
        channels: channels.map(u16::try_from).transpose().map_err(|e| corrupt("ai.audio_job_provenance", e))?,
    })
}

impl AiStore {
    /// Keep the origin of a job's audio result. A row that is already there stays as it is
    /// (`false`), so a job closed twice after a restart keeps its first record. An error when the
    /// job has no row.
    pub async fn put_audio_provenance(&self, p: &AudioProvenance) -> Result<bool, StoreError> {
        p.check()?;
        let sample_rate = p.sample_rate.map(i32::try_from).transpose().map_err(|_| StoreError::Query { detail: "sample rate out of range".into() })?;
        let channels = p.channels.map(i32::from);
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "INSERT INTO ai.audio_job_provenance (job_id, source_media_id, source_sha256, output_media_id, output_sha256, model_id, \
                 model_version, runtime_version, backend, params_json, sample_rate, channels) \
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6::text::uuid, $7, $8, $9, $10, $11, $12) ON CONFLICT (job_id) DO NOTHING",
                &[
                    &p.job_id,
                    &p.source_media_id,
                    &p.source_sha256,
                    &p.output_media_id,
                    &p.output_sha256,
                    &p.model_id,
                    &p.model_version,
                    &p.runtime_version,
                    &p.backend,
                    &p.params,
                    &sample_rate,
                    &channels,
                ],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n > 0)
    }

    pub async fn audio_provenance(&self, job_id: &str) -> Result<Option<AudioProvenance>, StoreError> {
        check_uuid("job id", job_id)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let row = client
            .query_opt(&format!("SELECT {COLS} FROM ai.audio_job_provenance WHERE job_id = $1::text::uuid"), &[&job_id])
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        row.as_ref().map(from_row).transpose()
    }
}
