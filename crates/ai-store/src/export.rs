//! Export of the decision registry to a folder the person chose (`CFA4-DONOR-UPSTASH-WORKFLOW-001`
//! 8.5). PostgreSQL stays the source. No media content, path or secret is written: only listed
//! fields go out, and a word that looks like a path is replaced. The application writes no git.

use std::io::Write;
use std::path::{Path, PathBuf};

use cfa4_ai_runtime_api::{DecisionRecord, DeviceProfile, device_fingerprint};
use cfa4_store::StoreError;
use cfa4_store::ext::{postgres_error, query_error};
use serde_json::{Value, json};

use super::{AiStore, DecisionOutcome, DecisionState, PolicyState, corrupt};
use cfa4_ai_runtime_api::GpuRuleContent;

/// Version of the exported layout and of both schemas.
const SCHEMA_VERSION: u32 = 1;
const PAGE: i64 = 500;
/// The record inputs that leave the database, besides `snapshot.*`.
const INPUTS: &[&str] = &[
    "agent_id",
    "task_id",
    "run_id",
    "step_id",
    "policy_version",
    "confidence",
    "task",
    "requires_gpu",
    "min_vram_bytes",
    "min_ram_bytes",
    "required_precision",
    "precision",
    "technology",
    "device_id",
    "device_fingerprint",
    "driver_version",
    "model_hash",
    "priority",
    "gpu_rules_version",
    "gpu_rules_applied",
];

const DECISION_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "CFA4 GPU decision, one line of decisions/*/decisions.jsonl",
  "type": "object",
  "additionalProperties": false,
  "required": ["schema_version", "decision_id", "plan_id", "state", "chosen_backend", "rejected_candidates", "rationale", "timestamp_ms", "inputs"],
  "properties": {
    "schema_version": { "const": 1 },
    "decision_id": { "type": "string" },
    "plan_id": { "type": "string" },
    "state": { "enum": ["preliminary", "final", "closed", "validated", "rejected"] },
    "chosen_backend": { "type": "string" },
    "rejected_candidates": { "type": "array", "items": { "type": "string" } },
    "rationale": { "type": "string" },
    "timestamp_ms": { "type": "integer", "minimum": 0 },
    "inputs": { "type": "object", "additionalProperties": { "type": "string" } }
  }
}
"#;

const CAPABILITY_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "CFA4 GPU capability, one item of hardware/gpu-inventory.json",
  "type": "object",
  "additionalProperties": false,
  "required": ["id", "fingerprint", "vendor", "model", "driver_version", "runtime_version", "vram_total_bytes", "backends", "precisions", "available"],
  "properties": {
    "id": { "type": "string" },
    "fingerprint": { "type": "string" },
    "vendor": { "type": "string" },
    "model": { "type": "string" },
    "driver_version": { "type": ["string", "null"] },
    "runtime_version": { "type": ["string", "null"] },
    "vram_total_bytes": { "type": ["integer", "null"], "minimum": 0 },
    "backends": { "type": "array", "items": { "type": "string" } },
    "precisions": { "type": "array", "items": { "type": "string" } },
    "available": { "type": "boolean" }
  }
}
"#;

/// What an export wrote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExportSummary {
    pub decisions: u64,
    pub outcomes: u64,
    pub experiences: u64,
    pub rules: u64,
}

fn failed(e: std::io::Error) -> StoreError {
    StoreError::Query { detail: format!("export: {e}") }
}

/// Replace every word that could be a path or carry a credential.
fn scrub(text: &str) -> String {
    let private = |word: &str| {
        let lower = word.to_ascii_lowercase();
        word.starts_with('/')
            || word.starts_with('~')
            || word.contains("://")
            || word.contains('\\')
            || word.contains("=/")
            || ["token", "password", "secret", "api_key", "apikey"].iter().any(|key| lower.contains(key))
    };
    text.split(' ').map(|word| if private(word) { "[removed]" } else { word }).collect::<Vec<_>>().join(" ")
}

fn create(root: &Path, relative: &str) -> Result<std::fs::File, StoreError> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    std::fs::File::options().write(true).create_new(true).open(path).map_err(failed)
}

fn line(file: &mut std::fs::File, value: &Value) -> Result<(), StoreError> {
    serde_json::to_writer(&mut *file, value).map_err(query_error)?;
    file.write_all(b"\n").map_err(failed)
}

fn state_name(state: DecisionState) -> &'static str {
    match state {
        DecisionState::Preliminary => "preliminary",
        DecisionState::Final => "final",
        DecisionState::Closed => "closed",
        DecisionState::Validated => "validated",
        DecisionState::Rejected => "rejected",
    }
}

fn outcome_value(outcome: &DecisionOutcome) -> Value {
    json!({
        "schema_version": SCHEMA_VERSION,
        "decision_id": scrub(&outcome.decision_id),
        "attempt": outcome.attempt,
        "status": outcome.status.name(),
        "failure_class": outcome.failure_class,
        "device": outcome.device,
        "peak_vram_bytes": outcome.peak_vram_bytes,
        "peak_ram_bytes": outcome.peak_ram_bytes,
        "run_ms": outcome.run_ms,
        "load_ms": outcome.load_ms,
        "energy_mj": outcome.energy_mj,
        "estimated_vram_bytes": outcome.estimated_vram_bytes,
        "fallback": outcome.fallback.as_deref().map(scrub),
    })
}

fn inventory(devices: &[DeviceProfile]) -> Value {
    devices
        .iter()
        .map(|d| {
            json!({
                "id": scrub(&d.id),
                "fingerprint": device_fingerprint(d),
                "vendor": format!("{:?}", d.vendor),
                "model": d.model,
                "driver_version": d.driver_version,
                "runtime_version": d.runtime_version,
                "vram_total_bytes": d.memory.dedicated_vram_total_bytes,
                "backends": d.supported_backends.iter().map(|b| format!("{b:?}")).collect::<Vec<_>>(),
                "precisions": d.compute.supported_precisions,
                "available": d.is_available,
            })
        })
        .collect()
}

impl AiStore {
    /// Write the registry under `parent/GPU-AGENT-DECISIONS`. The folder must not exist yet, so
    /// an export never overwrites anything.
    pub async fn export_gpu_decisions(&self, parent: &Path, devices: &[DeviceProfile]) -> Result<ExportSummary, StoreError> {
        let root: PathBuf = parent.join("GPU-AGENT-DECISIONS");
        std::fs::create_dir(&root).map_err(failed)?;
        for dir in [
            "decisions/pending",
            "decisions/validated",
            "decisions/rejected",
            "execution/results",
            "execution/failures",
            "learning/validated-experiences",
            "learning/candidate-rules",
            "policies/gpu-allocation",
            "policies/compatibility",
        ] {
            std::fs::create_dir_all(root.join(dir)).map_err(failed)?;
        }
        create(&root, "registry/decision-schema.json")?.write_all(DECISION_SCHEMA.as_bytes()).map_err(failed)?;
        create(&root, "registry/gpu-capability-schema.json")?.write_all(CAPABILITY_SCHEMA.as_bytes()).map_err(failed)?;
        line(&mut create(&root, "hardware/gpu-inventory.json")?, &inventory(devices))?;

        let mut summary = ExportSummary::default();
        let mut pending = create(&root, "decisions/pending/decisions.jsonl")?;
        let mut validated = create(&root, "decisions/validated/decisions.jsonl")?;
        let mut rejected = create(&root, "decisions/rejected/decisions.jsonl")?;
        let mut results = create(&root, "execution/results/outcomes.jsonl")?;
        let mut failures = create(&root, "execution/failures/outcomes.jsonl")?;
        let mut reviews = create(&root, "audit/reviews.jsonl")?;
        let mut after = String::new();
        loop {
            let client = cfa4_store::ext::client(&self.store).await?;
            let rows = client
                .query("SELECT decision_id, record FROM ai.decision_record WHERE decision_id > $1 ORDER BY decision_id LIMIT $2", &[&after, &PAGE])
                .await
                .map_err(postgres_error)?;
            drop(client);
            let Some(last) = rows.last() else { break };
            after = last.try_get(0).map_err(|e| corrupt("ai.decision_record", e))?;
            for row in &rows {
                let doc: Value = row.try_get(1).map_err(|e| corrupt("ai.decision_record", e))?;
                let record: DecisionRecord = serde_json::from_value(doc).map_err(|e| corrupt("ai.decision_record", e))?;
                let state = self.decision_state(&record.decision_id).await?.unwrap_or(DecisionState::Preliminary);
                let inputs: serde_json::Map<String, Value> = record
                    .inputs
                    .iter()
                    .filter(|(key, _)| INPUTS.contains(&key.as_str()) || key.starts_with("snapshot."))
                    .map(|(key, value)| (scrub(key), Value::String(scrub(value))))
                    .collect();
                let file = match state {
                    DecisionState::Validated => &mut validated,
                    DecisionState::Rejected => &mut rejected,
                    DecisionState::Preliminary | DecisionState::Final | DecisionState::Closed => &mut pending,
                };
                line(
                    file,
                    &json!({
                        "schema_version": SCHEMA_VERSION,
                        "decision_id": scrub(&record.decision_id),
                        "plan_id": scrub(&record.plan_id),
                        "state": state_name(state),
                        "chosen_backend": scrub(&record.chosen_backend),
                        "rejected_candidates": record.rejected_candidates.iter().map(|c| scrub(c)).collect::<Vec<_>>(),
                        "rationale": scrub(&record.rationale),
                        "timestamp_ms": record.timestamp_ms,
                        "inputs": inputs,
                    }),
                )?;
                summary.decisions = summary.decisions.saturating_add(1);
                for outcome in self.decision_outcomes(&record.decision_id).await? {
                    let file = if outcome.failure_class.is_some() { &mut failures } else { &mut results };
                    line(file, &outcome_value(&outcome))?;
                    summary.outcomes = summary.outcomes.saturating_add(1);
                }
                for review in self.decision_reviews(&record.decision_id).await? {
                    line(&mut reviews, &review)?;
                }
            }
        }

        let mut experiences = create(&root, "learning/validated-experiences/experiences.jsonl")?;
        for row in self.experience().await? {
            line(&mut experiences, &serde_json::to_value(&row).map_err(query_error)?)?;
            summary.experiences = summary.experiences.saturating_add(1);
        }
        let mut candidates = create(&root, "learning/candidate-rules/candidates.jsonl")?;
        let mut allocation = create(&root, "policies/gpu-allocation/rules.jsonl")?;
        let mut compatibility = create(&root, "policies/compatibility/rules.jsonl")?;
        let mut policy_audit = create(&root, "audit/policy.jsonl")?;
        for mut candidate in self.policy_candidates().await? {
            candidate.proposed_by = scrub(&candidate.proposed_by);
            candidate.reason = candidate.reason.as_deref().map(scrub);
            let value = serde_json::to_value(&candidate).map_err(query_error)?;
            match candidate.state {
                PolicyState::Proposed => line(&mut candidates, &value)?,
                PolicyState::Approved => {
                    let file = if matches!(candidate.content, GpuRuleContent::Exclude { .. }) { &mut compatibility } else { &mut allocation };
                    line(file, &value)?;
                }
                PolicyState::Rejected | PolicyState::Revoked => {}
            }
            if candidate.state != PolicyState::Proposed {
                line(&mut policy_audit, &value)?;
            }
            summary.rules = summary.rules.saturating_add(1);
        }
        line(
            &mut create(&root, "reports/summary.json")?,
            &json!({
                "schema_version": SCHEMA_VERSION,
                "decisions": summary.decisions,
                "outcomes": summary.outcomes,
                "experiences": summary.experiences,
                "rules": summary.rules,
            }),
        )?;
        Ok(summary)
    }

    /// The reviews of a decision, oldest first, as export lines.
    async fn decision_reviews(&self, decision_id: &str) -> Result<Vec<Value>, StoreError> {
        let client = cfa4_store::ext::client(&self.store).await?;
        let rows = client
            .query(
                "SELECT verdict, reviewer_kind, reviewed_by, reason FROM ai.decision_review WHERE decision_id = $1 ORDER BY review_id LIMIT $2",
                &[&decision_id, &PAGE],
            )
            .await
            .map_err(postgres_error)?;
        rows.iter()
            .map(|row| {
                let text = |index: usize| -> Result<String, StoreError> {
                    row.try_get::<_, String>(index).map(|v| scrub(&v)).map_err(|e| corrupt("ai.decision_review", e))
                };
                Ok(json!({ "decision_id": scrub(decision_id), "verdict": text(0)?, "reviewer_kind": text(1)?, "reviewed_by": text(2)?, "reason": text(3)? }))
            })
            .collect()
    }
}
