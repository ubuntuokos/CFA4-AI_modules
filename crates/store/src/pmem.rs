//! The `pmem` schema: the project memory of CFA4-AGENTIC-INTELLIGENCE-001 (chapter 6).
//!
//! Every operation takes a [`ProjectContext`], which only the registry ([`PmemStore::open`]) and
//! [`ProjectContext::verify`] produce. Every transaction runs as `cfa4_app_pmem` with
//! `cfa4.project_uuid` set for that transaction only, and fails when it cannot: forced row-level
//! security then keeps the projects apart even against a mistake in a query. It protects against
//! programming errors, not against hostile code in this process.

use std::path::{Component, Path};
use std::time::{SystemTime, UNIX_EPOCH};

use cfa4_pmem::{
    Actor, Link, MemorySpaceUuid, NewRecord, PmemError, ProjectContext, ProjectUuid, Provenance, Record, RecordId, RecordState, SpaceEntry, SpaceState,
    TransferPlan, TransferPreview,
};
use chrono::{DateTime, Utc};
use deadpool_postgres::Object;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio_postgres::{Row, Transaction};

use crate::{ErrorCode, Store, StoreError};

/// The oldest server the memory runs on (DATA-PG 2.3).
const MIN_VERSION_NUM: i32 = 180_000;
/// Most rows one search or history call returns.
const MAX_ROWS: i64 = 1_000;

/// Why a memory call failed: the database, or a rule of the memory itself.
#[derive(Debug)]
pub enum MemoryError {
    Store(StoreError),
    Rule(PmemError),
}

impl MemoryError {
    /// The stable English code (`DB_*` or `PMEM_*`).
    pub fn code(&self) -> String {
        match self {
            MemoryError::Store(e) => serde_json::to_value(e.code()).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default(),
            MemoryError::Rule(e) => e.code().to_owned(),
        }
    }
}

impl std::fmt::Display for MemoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MemoryError::Store(e) => write!(f, "{e:?}"),
            MemoryError::Rule(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for MemoryError {}

impl From<StoreError> for MemoryError {
    fn from(e: StoreError) -> Self {
        MemoryError::Store(e)
    }
}

impl From<PmemError> for MemoryError {
    fn from(e: PmemError) -> Self {
        MemoryError::Rule(e)
    }
}

impl From<tokio_postgres::Error> for MemoryError {
    fn from(e: tokio_postgres::Error) -> Self {
        MemoryError::Store(StoreError::postgres(e))
    }
}

/// The user's answer when a known project turns up at a second path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// The project lives at the new path now and keeps its memory.
    Moved,
    /// The new path is a copy: it must get a new `project_uuid` and starts with an empty memory.
    Copied,
}

fn require_version(version_num: i32) -> Result<(), StoreError> {
    if version_num >= MIN_VERSION_NUM {
        return Ok(());
    }
    Err(StoreError::Unavailable {
        code: ErrorCode::DbServerTooOld,
        detail: format!("server_version_num {version_num}"),
        hint: "Project memory needs PostgreSQL 18 or newer. The project opens and can be edited without it.".into(),
    })
}

/// A path the registry may keep: absolute, UTF-8, no `..`, at most 4096 bytes.
fn path_text<'a>(field: &'static str, path: &'a Path) -> Result<&'a str, PmemError> {
    match path.to_str() {
        Some(text) if path.is_absolute() && text.len() <= 4096 && !text.contains('\0') && path.components().all(|c| c != Component::ParentDir) => Ok(text),
        _ => Err(PmemError::Invalid(field)),
    }
}

/// Create `<data_home>/cfa4/project-memory/<space>` and refuse a symlink anywhere below `data_home`.
fn ensure_memory_dir(ctx: &ProjectContext, data_home: &Path) -> Result<(), MemoryError> {
    let dir = ctx.memory_dir(data_home)?;
    let io = |e: std::io::Error| MemoryError::Store(StoreError::query(e));
    let mut current = data_home.to_path_buf();
    for part in dir.strip_prefix(data_home).map_err(|_| PmemError::Invalid("memory directory"))?.components() {
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(PmemError::Invalid("memory directory").into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir_all(&current).map_err(io)?,
            Err(e) => return Err(io(e)),
        }
    }
    Ok(())
}

/// Enter `project` for the rest of the transaction. Fails closed.
async fn enter(tx: &Transaction<'_>, project: &ProjectUuid) -> Result<(), MemoryError> {
    tx.batch_execute("SET LOCAL ROLE cfa4_app_pmem").await?;
    let row = tx
        .query_one(
            "SELECT set_config('cfa4.project_uuid', $1, true), (SELECT rolsuper OR rolbypassrls FROM pg_roles WHERE rolname = current_user)",
            &[&project.as_str()],
        )
        .await?;
    if row.try_get::<_, bool>(1)? {
        return Err(StoreError::Query { detail: "cfa4_app_pmem bypasses row-level security: refusing to use it".into() }.into());
    }
    Ok(())
}

async fn begin<'a>(client: &'a mut Object, project: &ProjectUuid) -> Result<deadpool_postgres::Transaction<'a>, MemoryError> {
    let version: i32 = client.query_one("SELECT current_setting('server_version_num')::int", &[]).await?.try_get(0)?;
    require_version(version)?;
    let tx = client.transaction().await?;
    enter(&tx, project).await?;
    Ok(tx)
}

/// The serde name of a unit enum: the database stores exactly these words.
fn word<T: Serialize>(value: &T) -> Result<String, MemoryError> {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => Ok(s),
        _ => Err(StoreError::Query { detail: "not a unit enum".into() }.into()),
    }
}

fn unword<T: DeserializeOwned>(id: &str, text: String) -> Result<T, MemoryError> {
    serde_json::from_value(serde_json::Value::String(text)).map_err(|e| corrupt(id, e))
}

fn corrupt(id: &str, detail: impl std::fmt::Display) -> MemoryError {
    StoreError::Corrupt { id: id.to_owned(), detail: detail.to_string() }.into()
}

fn now() -> DateTime<Utc> {
    let micros = SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_micros()).ok()).unwrap_or(0);
    DateTime::from_timestamp_micros(micros).unwrap_or_default()
}

fn micros(t: Option<DateTime<Utc>>) -> Option<i64> {
    t.map(|t| t.timestamp_micros())
}

fn time(id: &str, us: i64) -> Result<DateTime<Utc>, MemoryError> {
    DateTime::from_timestamp_micros(us).ok_or_else(|| corrupt(id, "time out of range"))
}

/// SQL for a `timestamptz` from a microsecond parameter; NULL stays NULL.
fn ts(n: u8) -> String {
    format!("(timestamptz 'epoch' + ${n}::bigint * interval '1 microsecond')")
}

const SELECT: &str = "SELECT r.memory_space_uuid::text, r.project_uuid::text, r.record_id::text, r.category, r.knowledge, r.state, r.content, r.source, \
    (extract(epoch from r.created_at) * 1000000)::bigint, (extract(epoch from r.updated_at) * 1000000)::bigint, \
    (extract(epoch from r.valid_from) * 1000000)::bigint, (extract(epoch from r.valid_to) * 1000000)::bigint, r.superseded_by::text, r.version, \
    p.source_file, p.source_hash, p.tool, p.model, p.model_version, p.run_id, p.confidence_milli \
    FROM pmem.records r LEFT JOIN pmem.provenance p ON p.memory_space_uuid = r.memory_space_uuid AND p.record_id = r.record_id";

/// Decode a row and check again that it belongs to the context (6.7).
fn record(ctx: &ProjectContext, row: &Row) -> Result<Record, MemoryError> {
    let id: String = row.try_get(2)?;
    let superseded: Option<String> = row.try_get(12)?;
    let confidence: Option<i32> = row.try_get(20)?;
    let version: i32 = row.try_get(13)?;
    let opt = |i: usize| -> Result<Option<DateTime<Utc>>, MemoryError> { row.try_get::<_, Option<i64>>(i)?.map(|us| time(&id, us)).transpose() };
    let found = Record {
        memory_space_uuid: MemorySpaceUuid::parse(&row.try_get::<_, String>(0)?)?,
        project_uuid: ProjectUuid::parse(&row.try_get::<_, String>(1)?)?,
        record_id: RecordId::parse(&id)?,
        body: NewRecord {
            category: unword(&id, row.try_get(3)?)?,
            knowledge: unword(&id, row.try_get(4)?)?,
            content: row.try_get(6)?,
            source: row.try_get(7)?,
            valid_from: opt(10)?,
            valid_to: opt(11)?,
            provenance: Provenance {
                source_file: row.try_get(14)?,
                source_hash: row.try_get(15)?,
                tool: row.try_get(16)?,
                model: row.try_get(17)?,
                model_version: row.try_get(18)?,
                run_id: row.try_get(19)?,
                confidence_milli: confidence.map(|c| u16::try_from(c).map_err(|e| corrupt(&id, e))).transpose()?,
            },
        },
        state: unword(&id, row.try_get(5)?)?,
        version: u32::try_from(version).map_err(|e| corrupt(&id, e))?,
        created_at: time(&id, row.try_get(8)?)?,
        updated_at: time(&id, row.try_get(9)?)?,
        superseded_by: superseded.as_deref().map(RecordId::parse).transpose()?,
    };
    ctx.check(&found.project_uuid, &found.memory_space_uuid)?;
    Ok(found)
}

async fn load(tx: &Transaction<'_>, ctx: &ProjectContext, id: &RecordId, lock: bool) -> Result<Option<Record>, MemoryError> {
    let lock = if lock { " FOR UPDATE OF r" } else { "" };
    let row = tx
        .query_opt(
            &format!("{SELECT} WHERE r.memory_space_uuid = $1::text::uuid AND r.record_id = $2::text::uuid{lock}"),
            &[&ctx.space().as_str(), &id.as_str()],
        )
        .await?;
    row.as_ref().map(|r| record(ctx, r)).transpose()
}

async fn require(tx: &Transaction<'_>, ctx: &ProjectContext, id: &RecordId, lock: bool) -> Result<Record, MemoryError> {
    load(tx, ctx, id, lock).await?.ok_or_else(|| PmemError::Invalid("record").into())
}

async fn audit(tx: &Transaction<'_>, ctx: &ProjectContext, operation: &str, id: Option<&RecordId>) -> Result<(), MemoryError> {
    tx.execute(
        "INSERT INTO pmem.audit (memory_space_uuid, project_uuid, operation, record_id) VALUES ($1::text::uuid, $2::text::uuid, $3, $4::text::uuid)",
        &[&ctx.space().as_str(), &ctx.project().as_str(), &operation, &id.map(RecordId::as_str)],
    )
    .await?;
    Ok(())
}

async fn insert(tx: &Transaction<'_>, r: &Record) -> Result<(), MemoryError> {
    let version = i32::try_from(r.version).map_err(|_| PmemError::Invalid("version"))?;
    let sql = format!(
        "INSERT INTO pmem.records (memory_space_uuid, project_uuid, record_id, category, knowledge, state, content, source, created_at, updated_at, valid_from, valid_to, version) \
         VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4, $5, $6, $7, $8, {}, {}, {}, {}, $13)",
        ts(9),
        ts(10),
        ts(11),
        ts(12)
    );
    let b = &r.body;
    tx.execute(
        &sql,
        &[
            &r.memory_space_uuid.as_str(),
            &r.project_uuid.as_str(),
            &r.record_id.as_str(),
            &word(&b.category)?,
            &word(&b.knowledge)?,
            &word(&r.state)?,
            &b.content,
            &b.source,
            &r.created_at.timestamp_micros(),
            &r.updated_at.timestamp_micros(),
            &micros(b.valid_from),
            &micros(b.valid_to),
            &version,
        ],
    )
    .await?;
    let p = &b.provenance;
    tx.execute(
        "INSERT INTO pmem.provenance (memory_space_uuid, project_uuid, record_id, source_file, source_hash, tool, model, model_version, run_id, confidence_milli) \
         VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4, $5, $6, $7, $8, $9, $10)",
        &[
            &r.memory_space_uuid.as_str(),
            &r.project_uuid.as_str(),
            &r.record_id.as_str(),
            &p.source_file,
            &p.source_hash,
            &p.tool,
            &p.model,
            &p.model_version,
            &p.run_id,
            &p.confidence_milli.map(i32::from),
        ],
    )
    .await?;
    Ok(())
}

async fn new_id(tx: &Transaction<'_>) -> Result<RecordId, MemoryError> {
    let text: String = tx.query_one("SELECT pmem.uuid7()::text", &[]).await?.try_get(0)?;
    Ok(RecordId::parse(&text)?)
}

/// The project memory of one CFA4 cluster.
pub struct PmemStore {
    store: Store,
}

impl Store {
    pub fn pmem(&self) -> PmemStore {
        PmemStore { store: self.clone() }
    }
}

impl PmemStore {
    /// The context of the open project: registers its one memory space on first use, follows a moved
    /// file, and refuses (`PMEM_SPACE_UNRESOLVED`) while the same project exists at two paths and the
    /// user has not answered ([`PmemStore::resolve`]). `data_home` is `$XDG_DATA_HOME`.
    pub async fn open(&self, project: &ProjectUuid, project_file: &Path, data_home: &Path) -> Result<ProjectContext, MemoryError> {
        let path = path_text("project path", project_file)?;
        let root = data_home.join("cfa4").join("project-memory");
        let root = path_text("data directory", &root)?;
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, project).await?;
        tx.execute(
            "INSERT INTO pmem.registry (project_uuid, project_path, storage_root) VALUES ($1::text::uuid, $2, $3) ON CONFLICT (project_uuid) DO NOTHING",
            &[&project.as_str(), &path, &root],
        )
        .await?;
        let row = tx
            .query_one(
                "SELECT memory_space_uuid::text, state, project_path, pending_path FROM pmem.registry WHERE project_uuid = $1::text::uuid FOR UPDATE",
                &[&project.as_str()],
            )
            .await?;
        let space = MemorySpaceUuid::parse(&row.try_get::<_, String>(0)?)?;
        let mut state: SpaceState = unword(space.as_str(), row.try_get(1)?)?;
        let known: String = row.try_get(2)?;
        let pending: Option<String> = row.try_get(3)?;
        if state == SpaceState::AwaitingUser && pending.as_deref().is_some_and(|p| !Path::new(p).exists()) {
            // the second file is gone: there is nothing left to ask
            state = SpaceState::Active;
            tx.execute("UPDATE pmem.registry SET state = 'active', pending_path = NULL WHERE project_uuid = $1::text::uuid", &[&project.as_str()]).await?;
        }
        if state == SpaceState::Active && known != path {
            if Path::new(&known).exists() {
                state = SpaceState::AwaitingUser;
                tx.execute(
                    "UPDATE pmem.registry SET state = 'awaiting_user', pending_path = $2 WHERE project_uuid = $1::text::uuid",
                    &[&project.as_str(), &path],
                )
                .await?;
            } else {
                tx.execute("UPDATE pmem.registry SET project_path = $2 WHERE project_uuid = $1::text::uuid", &[&project.as_str(), &path]).await?;
            }
        }
        tx.commit().await?;
        let entry = SpaceEntry { memory_space_uuid: space, project_uuid: project.clone(), state };
        let ctx = ProjectContext::verify(project, Some(&entry))?;
        ensure_memory_dir(&ctx, data_home)?;
        Ok(ctx)
    }

    /// Answer "moved or copied" for the pending `second_path` (`human_only`: [`Actor::User`]).
    /// After [`Resolution::Copied`] the caller gives the copy a new `project_uuid`.
    pub async fn resolve(&self, actor: Actor, project: &ProjectUuid, second_path: &Path, answer: Resolution) -> Result<(), MemoryError> {
        if actor != Actor::User {
            return Err(PmemError::HumanOnly.into());
        }
        let path = path_text("project path", second_path)?;
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, project).await?;
        let sql = match answer {
            Resolution::Moved => "UPDATE pmem.registry SET state = 'active', project_path = pending_path, pending_path = NULL",
            Resolution::Copied => "UPDATE pmem.registry SET state = 'active', pending_path = NULL",
        };
        let n = tx.execute(&format!("{sql} WHERE project_uuid = $1::text::uuid AND pending_path = $2"), &[&project.as_str(), &path]).await?;
        if n != 1 {
            return Err(PmemError::Invalid("pending path").into());
        }
        tx.commit().await?;
        Ok(())
    }

    /// How many records of the context's space are in each state.
    pub async fn status(&self, ctx: &ProjectContext) -> Result<Vec<(RecordState, u64)>, MemoryError> {
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, ctx.project()).await?;
        let rows = tx
            .query("SELECT state::text, count(*) FROM pmem.records WHERE memory_space_uuid = $1::text::uuid GROUP BY 1 ORDER BY 1", &[&ctx.space().as_str()])
            .await?;
        rows.iter()
            .map(|row| {
                let state: RecordState = unword(ctx.space().as_str(), row.try_get(0)?)?;
                let count = u64::try_from(row.try_get::<_, i64>(1)?).map_err(|_| PmemError::Invalid("record count"))?;
                Ok((state, count))
            })
            .collect()
    }

    /// Write a new record in the context's space; it starts `Generated`.
    pub async fn add(&self, ctx: &ProjectContext, body: NewRecord) -> Result<Record, MemoryError> {
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, ctx.project()).await?;
        let id = new_id(&tx).await?;
        let record = body.into_record(ctx, id, now())?;
        insert(&tx, &record).await?;
        audit(&tx, ctx, "add", Some(&record.record_id)).await?;
        tx.commit().await?;
        Ok(record)
    }

    pub async fn get(&self, ctx: &ProjectContext, id: &RecordId) -> Result<Option<Record>, MemoryError> {
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, ctx.project()).await?;
        load(&tx, ctx, id, false).await
    }

    /// Records of this space whose content holds `text` (case-insensitive, and accent-insensitive
    /// when the cluster has `unaccent`), newest first. Rejected and superseded ones are left out.
    pub async fn search(&self, ctx: &ProjectContext, text: &str, limit: u32) -> Result<Vec<Record>, MemoryError> {
        if text.len() > 4096 || text.contains('\0') {
            return Err(PmemError::Invalid("search text").into());
        }
        let limit = i64::from(limit).min(MAX_ROWS);
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, ctx.project()).await?;
        let folded: bool = tx.query_one("SELECT to_regprocedure('pmem.fold(text)') IS NOT NULL", &[]).await?.try_get(0)?;
        let fold = if folded { "pmem.fold" } else { "lower" };
        let escaped = text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let rows = tx
            .query(
                &format!(
                    "{SELECT} WHERE r.memory_space_uuid = $1::text::uuid AND r.state NOT IN ('REJECTED', 'SUPERSEDED') \
                     AND {fold}(r.content) LIKE '%' || {fold}($2) || '%' ORDER BY r.updated_at DESC, r.record_id LIMIT $3"
                ),
                &[&ctx.space().as_str(), &escaped, &limit],
            )
            .await?;
        rows.iter().map(|r| record(ctx, r)).collect()
    }

    /// The earlier versions of a record, oldest first.
    pub async fn history(&self, ctx: &ProjectContext, id: &RecordId) -> Result<Vec<Record>, MemoryError> {
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, ctx.project()).await?;
        let rows = tx
            .query(
                "SELECT doc FROM pmem.versions WHERE memory_space_uuid = $1::text::uuid AND record_id = $2::text::uuid ORDER BY version LIMIT $3",
                &[&ctx.space().as_str(), &id.as_str(), &MAX_ROWS],
            )
            .await?;
        rows.iter()
            .map(|row| {
                let old: Record = serde_json::from_value(row.try_get(0)?).map_err(|e| corrupt(id.as_str(), e))?;
                ctx.check(&old.project_uuid, &old.memory_space_uuid)?;
                Ok(old)
            })
            .collect()
    }

    /// Move a record to another state; the previous version is kept. `successor` names the record
    /// that supersedes it. The engine sets `actor` and `evidence`, never the caller of a command.
    pub async fn change(
        &self,
        ctx: &ProjectContext,
        id: &RecordId,
        to: RecordState,
        actor: Actor,
        evidence: bool,
        successor: Option<&RecordId>,
    ) -> Result<Record, MemoryError> {
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, ctx.project()).await?;
        let old = require(&tx, ctx, id, true).await?;
        let by = match successor {
            Some(s) => Some(require(&tx, ctx, s, false).await?),
            None => None,
        };
        let next = old.moved(ctx, to, actor, evidence, by.as_ref(), now())?;
        let doc = serde_json::to_value(&old).map_err(StoreError::query)?;
        let old_version = i32::try_from(old.version).map_err(|_| PmemError::Invalid("version"))?;
        let new_version = i32::try_from(next.version).map_err(|_| PmemError::Invalid("version"))?;
        tx.execute(
            "INSERT INTO pmem.versions (memory_space_uuid, project_uuid, record_id, version, doc, replaced_by_actor) \
             VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4, $5, $6)",
            &[&ctx.space().as_str(), &ctx.project().as_str(), &id.as_str(), &old_version, &doc, &word(&actor)?],
        )
        .await?;
        let sql = format!(
            "UPDATE pmem.records SET state = $3, version = $4, updated_at = {}, superseded_by = $6::text::uuid \
             WHERE memory_space_uuid = $1::text::uuid AND record_id = $2::text::uuid",
            ts(5)
        );
        tx.execute(
            &sql,
            &[
                &ctx.space().as_str(),
                &id.as_str(),
                &word(&next.state)?,
                &new_version,
                &next.updated_at.timestamp_micros(),
                &next.superseded_by.as_ref().map(RecordId::as_str),
            ],
        )
        .await?;
        audit(&tx, ctx, "change", Some(id)).await?;
        tx.commit().await?;
        Ok(next)
    }

    /// Relate two records of the same space.
    pub async fn link(&self, ctx: &ProjectContext, from: &RecordId, to: &RecordId) -> Result<Link, MemoryError> {
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, ctx.project()).await?;
        let a = require(&tx, ctx, from, false).await?;
        let b = require(&tx, ctx, to, false).await?;
        let link = Link::between(ctx, &a, &b)?;
        tx.execute(
            "INSERT INTO pmem.links (memory_space_uuid, project_uuid, from_id, to_id) VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4::text::uuid) ON CONFLICT DO NOTHING",
            &[&ctx.space().as_str(), &ctx.project().as_str(), &from.as_str(), &to.as_str()],
        )
        .await?;
        audit(&tx, ctx, "link", Some(from)).await?;
        tx.commit().await?;
        Ok(link)
    }

    /// What a transfer of `ids` from `source` into `target` would copy. Writes nothing.
    pub async fn transfer_preview(&self, source: &ProjectContext, target: &ProjectContext, ids: &[RecordId]) -> Result<TransferPreview, MemoryError> {
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, source.project()).await?;
        Ok(plan(&tx, source, target, ids).await?.preview())
    }

    /// Copy the previewed records into `target` as new records (`human_only`: [`Actor::User`]), in
    /// one transaction. A source that changed since the preview refuses the whole transfer.
    pub async fn transfer_apply(
        &self,
        actor: Actor,
        source: &ProjectContext,
        target: &ProjectContext,
        ids: &[RecordId],
        approved: &TransferPreview,
    ) -> Result<Vec<Record>, MemoryError> {
        let mut client = self.store.client().await?;
        let tx = begin(&mut client, source.project()).await?;
        let plan = plan(&tx, source, target, ids).await?;
        enter(&tx, target.project()).await?;
        let mut fresh = Vec::with_capacity(ids.len());
        for _ in ids {
            fresh.push(new_id(&tx).await?);
        }
        let mut fresh = fresh.into_iter();
        // `plan` holds as many records as `ids`; an exhausted list would repeat a source id, which `apply` refuses
        let spare = ids.first().ok_or(PmemError::Invalid("record selection"))?;
        let copies = plan.apply(actor, approved, || fresh.next().unwrap_or_else(|| spare.clone()), now())?;
        for copy in &copies {
            insert(&tx, copy).await?;
            audit(&tx, target, "transfer", Some(&copy.record_id)).await?;
        }
        let sources: Vec<&str> = ids.iter().map(RecordId::as_str).collect();
        tx.execute(
            "INSERT INTO pmem.transfer (source_space_uuid, source_project_uuid, target_space_uuid, target_project_uuid, record_ids, preview_hash, approved_by) \
             VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4::text::uuid, $5::text[]::uuid[], $6, 'user')",
            &[&source.space().as_str(), &source.project().as_str(), &target.space().as_str(), &target.project().as_str(), &sources, &&approved.hash[..]],
        )
        .await?;
        tx.commit().await?;
        Ok(copies)
    }
}

/// Load the chosen records in the order given and check them as a transfer.
async fn plan(tx: &Transaction<'_>, source: &ProjectContext, target: &ProjectContext, ids: &[RecordId]) -> Result<TransferPlan, MemoryError> {
    if ids.is_empty() || ids.len() > cfa4_pmem::transfer::MAX_RECORDS {
        return Err(PmemError::Invalid("record selection").into());
    }
    let mut records = Vec::with_capacity(ids.len());
    for id in ids {
        records.push(require(tx, source, id, false).await?);
    }
    Ok(TransferPlan::new(source.clone(), target.clone(), records)?)
}

#[cfg(test)]
mod tests;
