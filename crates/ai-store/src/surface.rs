//! Agent surfaces (CFA4-AG-UI-INTEGRATION-001 F3, section 5.5): the latest
//! snapshot per project, job and surface. The snapshot is `cfa4-agent-ui`'s and
//! is checked again by its `restore`; here it is only a bounded document.

use cfa4_store::StoreError;
use cfa4_store::ext::{check_text, check_uuid};
use serde_json::Value;

use crate::{AiStore, corrupt};

/// Largest snapshot kept: the components and the data model of one surface.
pub const MAX_SURFACE_BYTES: usize = 3 << 20;
/// Most surfaces of one job read back.
pub const MAX_SURFACES: i64 = 16;

#[derive(Clone, Copy, Debug)]
pub struct SurfaceKey<'a> {
    pub project_uuid: &'a str,
    pub job_id: &'a str,
    pub surface_id: &'a str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceRow {
    pub surface_id: String,
    pub agent: String,
    pub version: u64,
    pub snapshot: Value,
}

fn check_key(key: SurfaceKey<'_>) -> Result<(), StoreError> {
    check_uuid("project", key.project_uuid)?;
    check_text("job", key.job_id, 1, 256)?;
    check_text("surface", key.surface_id, 1, 256)
}

impl AiStore {
    /// Keeps a snapshot; false when the stored one is as new or newer.
    pub async fn put_surface(&self, key: SurfaceKey<'_>, agent: &str, version: u64, snapshot: &Value) -> Result<bool, StoreError> {
        check_key(key)?;
        check_text("agent", agent, 1, 256)?;
        let version = i64::try_from(version).ok().filter(|v| *v > 0).ok_or_else(|| StoreError::Query { detail: "surface version out of range".into() })?;
        if serde_json::to_vec(snapshot).map_err(cfa4_store::ext::query_error)?.len() > MAX_SURFACE_BYTES {
            return Err(StoreError::Query { detail: format!("the surface is larger than {MAX_SURFACE_BYTES} bytes") });
        }
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "INSERT INTO ai.surface AS s (project_uuid, job_id, surface_id, agent, version, snapshot) VALUES ($1::text::uuid, $2, $3, $4, $5, $6) \
                 ON CONFLICT (project_uuid, job_id, surface_id) DO UPDATE SET agent = EXCLUDED.agent, version = EXCLUDED.version, \
                 snapshot = EXCLUDED.snapshot, updated_at = now() WHERE s.version < EXCLUDED.version",
                &[&key.project_uuid, &key.job_id, &key.surface_id, &agent, &version, snapshot],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n == 1)
    }

    /// The surfaces of one job of one project, at most [`MAX_SURFACES`].
    pub async fn surfaces(&self, project_uuid: &str, job_id: &str) -> Result<Vec<SurfaceRow>, StoreError> {
        check_uuid("project", project_uuid)?;
        check_text("job", job_id, 1, 256)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT surface_id, agent, version, snapshot FROM ai.surface WHERE project_uuid = $1::text::uuid AND job_id = $2 \
                 ORDER BY surface_id LIMIT $3",
                &[&project_uuid, &job_id, &MAX_SURFACES],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter()
            .map(|row| {
                let bad = |e: &dyn std::fmt::Display| corrupt("ai.surface", e);
                let version: i64 = row.try_get(2).map_err(|e| bad(&e))?;
                Ok(SurfaceRow {
                    surface_id: row.try_get(0).map_err(|e| bad(&e))?,
                    agent: row.try_get(1).map_err(|e| bad(&e))?,
                    version: u64::try_from(version).map_err(|e| bad(&e))?,
                    snapshot: row.try_get(3).map_err(|e| bad(&e))?,
                })
            })
            .collect()
    }

    /// Forgets a surface (`deleteSurface`); true when it was kept.
    pub async fn delete_surface(&self, key: SurfaceKey<'_>) -> Result<bool, StoreError> {
        check_key(key)?;
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "DELETE FROM ai.surface WHERE project_uuid = $1::text::uuid AND job_id = $2 AND surface_id = $3",
                &[&key.project_uuid, &key.job_id, &key.surface_id],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n > 0)
    }
}
