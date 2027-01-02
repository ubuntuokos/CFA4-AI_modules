//! The GPU-decision routes (`CFA4-DONOR-UPSTASH-WORKFLOW-001` 9.1): the editor reads the decision
//! registry and gives its verdict on proposed rules through them. Like every route they need the
//! service token, which only the editor engine holds; there the verdict command is `human_only`
//! (R5.12). The service therefore takes no actor from a request.

use std::path::PathBuf;

use cfa4_ai_runtime_api::RuntimeError;
use cfa4_ai_store::{AiStore, PolicyAction};
use cfa4_store::StoreError;
use cfa4_workforce::{ActorKind, HumanDecision, HumanDecisionKind};
use serde::Deserialize;
use serde_json::json;

use crate::api::{Service, bad, fail, ok, parse};

/// Rows of one page when the request names no `limit`.
const PAGE: u32 = 50;
/// Who a verdict is recorded as: the person at this computer, as for the decisions themselves.
const PERSON: &str = "user";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecideBody {
    candidate_id: String,
    action: Action,
    reason: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Approve,
    Reject,
    Revoke,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportBody {
    folder: PathBuf,
}

fn unavailable(e: impl std::fmt::Display) -> (u16, String) {
    (503, json!({"error": {"kind": "database_unavailable", "message": format!("the CFA4 database is not available: {e}")}}).to_string())
}

/// A refusal of the request is the caller's fault; anything else is the database's.
fn store_error(e: &StoreError) -> (u16, String) {
    match e {
        StoreError::Query { detail } => bad(detail),
        other => unavailable(other),
    }
}

/// Decision ids are UUIDs; nothing that would need percent-encoding is accepted.
fn plain(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
}

impl Service {
    async fn registry_db(&self) -> Result<&AiStore, (u16, String)> {
        self.onnx.store().await.map_err(unavailable)
    }

    /// `?id=` gives one decision; `?before=` and `?limit=` page through the list.
    pub(crate) async fn gpu_decisions(&self, query: &str) -> (u16, String) {
        let (mut id, mut before, mut limit) = (None, None, PAGE);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            match pair.split_once('=') {
                Some(("id", v)) if plain(v) => id = Some(v),
                Some(("before", v)) if plain(v) => before = Some(v),
                Some(("limit", v)) => match v.parse() {
                    Ok(n) => limit = n,
                    Err(_) => return bad("bad limit"),
                },
                _ => return bad("bad query"),
            }
        }
        let db = match self.registry_db().await {
            Ok(db) => db,
            Err(r) => return r,
        };
        match id {
            Some(id) => match db.decision_detail(id).await {
                Ok(Some(detail)) => ok(&detail),
                Ok(None) => bad("no such decision"),
                Err(e) => store_error(&e),
            },
            None => db.decision_page(before, limit).await.map_or_else(|e| store_error(&e), |page| ok(&page)),
        }
    }

    pub(crate) async fn gpu_experience(&self) -> (u16, String) {
        match self.registry_db().await {
            Ok(db) => db.experience().await.map_or_else(|e| store_error(&e), |rows| ok(&json!({"rows": rows}))),
            Err(r) => r,
        }
    }

    pub(crate) async fn gpu_policies(&self) -> (u16, String) {
        let db = match self.registry_db().await {
            Ok(db) => db,
            Err(r) => return r,
        };
        match (db.policy_candidates().await, db.approved_gpu_rules().await) {
            (Ok(candidates), Ok(rules)) => ok(&json!({"version": rules.version, "candidates": candidates})),
            (Err(e), _) | (_, Err(e)) => store_error(&e),
        }
    }

    pub(crate) async fn gpu_decide_policy(&self, body: &[u8]) -> (u16, String) {
        let request: DecideBody = match parse(body) {
            Ok(b) => b,
            Err(r) => return r,
        };
        let db = match self.registry_db().await {
            Ok(db) => db,
            Err(r) => return r,
        };
        let version = match db.approved_gpu_rules().await {
            Ok(rules) => rules.version,
            Err(e) => return store_error(&e),
        };
        let human = HumanDecision {
            actor: ActorKind::Human,
            decision: HumanDecisionKind::Approved,
            decided_by: PERSON.into(),
            reason: request.reason,
            decided_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            policy_version: format!("gpu-rules-{version}"),
        };
        let action = match request.action {
            Action::Approve => PolicyAction::Approve,
            Action::Reject => PolicyAction::Reject,
            Action::Revoke => PolicyAction::Revoke,
        };
        db.decide_policy(&request.candidate_id, action, &human).await.map_or_else(|e| store_error(&e), |version| ok(&json!({"version": version})))
    }

    /// Writes `GPU-AGENT-DECISIONS` under an existing folder the person chose.
    pub(crate) async fn gpu_export(&self, body: &[u8]) -> (u16, String) {
        let request: ExportBody = match parse(body) {
            Ok(b) => b,
            Err(r) => return r,
        };
        if !request.folder.is_absolute() || !request.folder.is_dir() {
            return bad("`folder` must be an existing folder with an absolute path");
        }
        let db = match self.registry_db().await {
            Ok(db) => db,
            Err(r) => return r,
        };
        let devices = match self.hardware.probe().await {
            Ok(report) => report.devices,
            Err(e) => return fail(&RuntimeError::from(e)),
        };
        db.export_gpu_decisions(&request.folder, &devices).await.map_or_else(
            |e| store_error(&e),
            |s| {
                ok(&json!({
                    "folder": request.folder.join("GPU-AGENT-DECISIONS"),
                    "decisions": s.decisions,
                    "outcomes": s.outcomes,
                    "experiences": s.experiences,
                    "rules": s.rules,
                }))
            },
        )
    }
}
