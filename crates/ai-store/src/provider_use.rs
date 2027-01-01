//! Consents and usage of external AI providers (CFA4-AG-UI-INTEGRATION-001 F6, ADR 0027). Giving
//! and withdrawing a consent is a `human_only` engine command; this only keeps what it decided.
//! No key and no content is stored.

use cfa4_provider::{Consent, ConsentSet, DataClass, MAX_CONSENTS, ProjectId};
use cfa4_store::StoreError;
use serde::{Deserialize, Serialize};

use crate::{AiStore, check_text, corrupt};

/// Most (endpoint, model) sums returned at once.
pub const MAX_USAGE_ROWS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageOutcome {
    Done,
    Failed,
    /// May still have cost money.
    Cancelled,
}

impl UsageOutcome {
    fn as_str(self) -> &'static str {
        match self {
            UsageOutcome::Done => "done",
            UsageOutcome::Failed => "failed",
            UsageOutcome::Cancelled => "cancelled",
        }
    }
}

/// One request to an endpoint. `None` means unknown, never zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewUsage {
    pub project: Option<ProjectId>,
    pub endpoint: String,
    pub model: String,
    pub outcome: UsageOutcome,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub estimated_cost_micros: Option<u64>,
}

/// The sums of one endpoint and model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTotal {
    pub endpoint: String,
    pub model: String,
    pub requests: u64,
    /// Requests without a cost estimate: the sum of cost does not include them.
    pub unpriced: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_cost_micros: u64,
}

fn class_name(class: DataClass) -> Result<&'static str, StoreError> {
    match class {
        DataClass::UserText => Ok("user_text"),
        DataClass::ProjectText => Ok("project_text"),
        DataClass::Media | DataClass::Private => Err(StoreError::Query { detail: "no consent can be given for this kind of data".into() }),
    }
}

fn number(value: Option<u64>) -> Result<Option<i64>, StoreError> {
    value.map(i64::try_from).transpose().map_err(|_| StoreError::Query { detail: "number out of range".into() })
}

impl AiStore {
    /// Keeps a consent; false when the same one is already in force.
    pub async fn grant_consent(&self, consent: &Consent, granted_by: &str) -> Result<bool, StoreError> {
        // The rules of what may be consented to are the policy's.
        ConsentSet::default().grant(consent.clone()).map_err(|e| StoreError::Query { detail: e.to_string() })?;
        check_text("granted by", granted_by, 1, 256)?;
        let data = class_name(consent.data)?;
        let project = String::from(consent.project.clone());
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "INSERT INTO ai.provider_consent (project_uuid, endpoint, destination, data, granted_by) \
                 SELECT $1::text::uuid, $2, $3, $4, $5 WHERE (SELECT count(*) FROM ai.provider_consent WHERE revoked_at IS NULL) < $6 \
                 ON CONFLICT (project_uuid, endpoint, destination, data) WHERE revoked_at IS NULL DO NOTHING",
                &[&project, &consent.endpoint, &consent.destination, &data, &granted_by, &i64::try_from(MAX_CONSENTS).unwrap_or(i64::MAX)],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n == 1)
    }

    /// Withdraws a consent; true when it was in force.
    pub async fn revoke_consent(&self, consent: &Consent) -> Result<bool, StoreError> {
        let data = class_name(consent.data)?;
        let project = String::from(consent.project.clone());
        let client = cfa4_store::ext::client(&self.store).await?;
        let n = client
            .execute(
                "UPDATE ai.provider_consent SET revoked_at = now() \
                 WHERE project_uuid = $1::text::uuid AND endpoint = $2 AND destination = $3 AND data = $4 AND revoked_at IS NULL",
                &[&project, &consent.endpoint, &consent.destination, &data],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(n > 0)
    }

    /// The consents in force, for the provider host's configuration.
    pub async fn consents(&self) -> Result<Vec<Consent>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let limit = i64::try_from(MAX_CONSENTS).unwrap_or(i64::MAX);
        let rows = client
            .query(
                "SELECT project_uuid::text, endpoint, destination, data FROM ai.provider_consent WHERE revoked_at IS NULL ORDER BY consent_id LIMIT $1",
                &[&limit],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter()
            .map(|row| {
                let bad = |e: &dyn std::fmt::Display| corrupt("ai.provider_consent", e);
                let project: String = row.try_get(0).map_err(|e| bad(&e))?;
                let data: String = row.try_get(3).map_err(|e| bad(&e))?;
                Ok(Consent {
                    project: ProjectId::parse(&project).map_err(|e| bad(&e))?,
                    endpoint: row.try_get(1).map_err(|e| bad(&e))?,
                    destination: row.try_get(2).map_err(|e| bad(&e))?,
                    data: match data.as_str() {
                        "user_text" => DataClass::UserText,
                        "project_text" => DataClass::ProjectText,
                        other => return Err(bad(&other)),
                    },
                })
            })
            .collect()
    }

    pub async fn record_usage(&self, used: &NewUsage) -> Result<(), StoreError> {
        check_text("endpoint", &used.endpoint, 1, 512)?;
        check_text("model", &used.model, 1, 512)?;
        let project = used.project.clone().map(String::from);
        let (input, output, cost) = (number(used.input_tokens)?, number(used.output_tokens)?, number(used.estimated_cost_micros)?);
        let client = cfa4_store::ext::client(&self.store).await?;
        client
            .execute(
                "INSERT INTO ai.provider_usage_record (project_uuid, endpoint, model, outcome, input_tokens, output_tokens, estimated_cost_micros) \
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7)",
                &[&project, &used.endpoint, &used.model, &used.outcome.as_str(), &input, &output, &cost],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        Ok(())
    }

    /// Sums per endpoint and model, of one project or of all.
    pub async fn usage_totals(&self, project: Option<&ProjectId>) -> Result<Vec<UsageTotal>, StoreError> {
        let project = project.cloned().map(String::from);
        let client = cfa4_store::ext::client(&self.store).await?;
        let limit = i64::try_from(MAX_USAGE_ROWS).unwrap_or(i64::MAX);
        let rows = client
            .query(
                "SELECT endpoint, model, count(*), count(*) FILTER (WHERE estimated_cost_micros IS NULL), \
                 least(coalesce(sum(input_tokens), 0), 9223372036854775807)::bigint, least(coalesce(sum(output_tokens), 0), 9223372036854775807)::bigint, \
                 least(coalesce(sum(estimated_cost_micros), 0), 9223372036854775807)::bigint \
                 FROM ai.provider_usage_record WHERE $1::text IS NULL OR project_uuid = $1::text::uuid \
                 GROUP BY endpoint, model ORDER BY endpoint, model LIMIT $2",
                &[&project, &limit],
            )
            .await
            .map_err(cfa4_store::ext::postgres_error)?;
        rows.iter()
            .map(|row| {
                let value = |i: usize| -> Result<u64, StoreError> {
                    let n: i64 = row.try_get(i).map_err(|e| corrupt("ai.provider_usage_record", e))?;
                    u64::try_from(n).map_err(|e| corrupt("ai.provider_usage_record", e))
                };
                Ok(UsageTotal {
                    endpoint: row.try_get(0).map_err(|e| corrupt("ai.provider_usage_record", e))?,
                    model: row.try_get(1).map_err(|e| corrupt("ai.provider_usage_record", e))?,
                    requests: value(2)?,
                    unpriced: value(3)?,
                    input_tokens: value(4)?,
                    output_tokens: value(5)?,
                    estimated_cost_micros: value(6)?,
                })
            })
            .collect()
    }
}
