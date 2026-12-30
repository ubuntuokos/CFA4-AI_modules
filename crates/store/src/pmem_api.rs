//! The `memory.*` methods on the open project's memory (CFA4-AGENTIC-INTELLIGENCE-001 6.8).
//!
//! The host supplies the [`ProjectContext`] (from [`PmemStore::open`](crate::pmem::PmemStore::open))
//! and the [`Actor`]; neither is ever read from the parameters. `memory.confirm` and
//! `memory.space.resolve` are `human_only`: any actor but [`Actor::User`] is refused.
//!
//! Not here yet: restore (E6), transfer, export and import (E12), index rebuild (waits for PG-4).

use std::path::Path;

use cfa4_pmem::{Actor, NewRecord, ProjectContext, ProjectUuid, RecordId, RecordState};
use serde_json::{Value, json};

use crate::Store;
use crate::pmem::{MemoryError, Resolution};

/// Rows a search returns when the caller names no limit.
const DEFAULT_LIMIT: u32 = 50;

/// A refused call, with a stable code (`MEMORY_BAD_PARAMS`, `PMEM_*` or `DB_*`).
#[derive(Debug)]
pub struct ApiError {
    pub code: String,
    pub message: String,
}

impl From<MemoryError> for ApiError {
    fn from(e: MemoryError) -> Self {
        ApiError { code: e.code(), message: e.to_string() }
    }
}

fn bad(message: impl Into<String>) -> ApiError {
    ApiError { code: "MEMORY_BAD_PARAMS".into(), message: message.into() }
}

fn text<'a>(p: &'a Value, key: &str) -> Result<&'a str, ApiError> {
    p.get(key).and_then(Value::as_str).ok_or_else(|| bad(format!("`{key}` must be a string")))
}

fn record_id(p: &Value, key: &str) -> Result<RecordId, ApiError> {
    RecordId::parse(text(p, key)?).map_err(|e| bad(format!("`{key}`: {e}")))
}

fn to_json(value: impl serde::Serialize) -> Result<Value, ApiError> {
    serde_json::to_value(value).map_err(|e| ApiError { code: "MEMORY_INTERNAL".into(), message: e.to_string() })
}

/// Whether [`handle`] serves `method`. `memory.space.resolve` has no context yet: see [`resolve`].
pub fn owns(method: &str) -> bool {
    matches!(method, "memory.status" | "memory.search" | "memory.history" | "memory.add" | "memory.supersede" | "memory.reject" | "memory.confirm")
}

/// Run one `memory.*` method in the context's own memory space.
pub async fn handle(store: &Store, ctx: &ProjectContext, actor: Actor, method: &str, p: &Value) -> Result<Value, ApiError> {
    let memory = store.pmem();
    match method {
        "memory.status" => {
            let states = memory.status(ctx).await?;
            let states =
                states.into_iter().map(|(state, count)| Ok(json!({ "state": to_json(state)?, "count": count }))).collect::<Result<Vec<_>, ApiError>>()?;
            Ok(json!({ "projectUuid": ctx.project().as_str(), "memorySpaceUuid": ctx.space().as_str(), "states": states }))
        }
        "memory.search" => {
            let limit = match p.get("limit") {
                None | Some(Value::Null) => DEFAULT_LIMIT,
                Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| bad("`limit` must be a non-negative integer"))?,
            };
            let records = memory.search(ctx, text(p, "text")?, limit).await?;
            Ok(json!({ "records": to_json(records)? }))
        }
        "memory.history" => {
            let id = record_id(p, "id")?;
            let record = memory.get(ctx, &id).await?;
            let versions = memory.history(ctx, &id).await?;
            Ok(json!({ "record": to_json(record)?, "versions": to_json(versions)? }))
        }
        "memory.add" => {
            let body: NewRecord = serde_json::from_value(p.get("record").cloned().unwrap_or(Value::Null)).map_err(|e| bad(format!("`record`: {e}")))?;
            to_json(memory.add(ctx, body).await?)
        }
        "memory.supersede" => {
            let (id, by) = (record_id(p, "id")?, record_id(p, "successorId")?);
            to_json(memory.change(ctx, &id, RecordState::Superseded, actor, false, Some(&by)).await?)
        }
        "memory.reject" => to_json(memory.change(ctx, &record_id(p, "id")?, RecordState::Rejected, actor, false, None).await?),
        "memory.confirm" => to_json(memory.change(ctx, &record_id(p, "id")?, RecordState::UserConfirmed, actor, false, None).await?),
        _ => Err(bad(format!("unknown memory method `{method}`"))),
    }
}

/// `memory.space.resolve` (`human_only`): `{"path": …, "answer": "moved" | "copied"}` for the second
/// path of `project`. It runs before a context exists, so the host names the project.
pub async fn resolve(store: &Store, project: &ProjectUuid, actor: Actor, p: &Value) -> Result<Value, ApiError> {
    let answer = match text(p, "answer")? {
        "moved" => Resolution::Moved,
        "copied" => Resolution::Copied,
        _ => return Err(bad("`answer` must be `moved` or `copied`")),
    };
    store.pmem().resolve(actor, project, Path::new(text(p, "path")?), answer).await?;
    Ok(json!({ "resolved": text(p, "answer")? }))
}
