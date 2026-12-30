//! The durable work log on PostgreSQL (`ctx` schema, CFA4-APP-CONTEXT-MODE-001 C2-3): the same
//! rules as [`cfa4_ctx::MemoryCtxLog`], over the shared cluster.
//!
//! The text of an entry is already redacted by [`LogEntry::new`]; this module only stores and
//! reads it. Search is typed (words, source, level, time range): the caller never sends SQL.
//! Accent-insensitive matching needs the `pg_trgm` and `unaccent` extensions (`ctx.fold`); without
//! them the search falls back to case-insensitive matching and says nothing is wrong.
//!
//! These methods wait for the database. The engine never calls them on its own thread: a
//! write-behind writer (like [`SessionMirror`](crate::mirror)) is the next step.

use cfa4_ctx::{DEFAULT_RETENTION_DAYS, Level, LogEntry, MAX_HITS, MAX_RETENTION_DAYS, Query, RefKind, Reference, Source, Stats};
use tokio_postgres::types::ToSql;

use crate::ctx_blob::BlobDir;
use crate::{Store, StoreError};

/// The log of a store.
pub struct CtxLogStore {
    store: Store,
    blobs: Option<BlobDir>,
}

impl Store {
    pub fn ctx_log(&self) -> CtxLogStore {
        CtxLogStore { store: self.clone(), blobs: None }
    }
}

const COLUMNS: &str =
    "id::text AS id, project_ref, (extract(epoch FROM ts) * 1000)::bigint AS ts_ms, source, level, title, body, body_sha256, body_size, ref_kind, ref_id";

fn corrupt(id: &str, detail: impl Into<String>) -> StoreError {
    StoreError::Corrupt { id: id.to_owned(), detail: detail.into() }
}

fn source_of(id: &str, s: &str) -> Result<Source, StoreError> {
    Ok(match s {
        "event" => Source::Event,
        "job" => Source::Job,
        "task" => Source::Task,
        "export" => Source::Export,
        "qc" => Source::Qc,
        "tool" => Source::Tool,
        other => return Err(corrupt(id, format!("unknown source {other:?}"))),
    })
}

fn level_of(id: &str, s: &str) -> Result<Level, StoreError> {
    Ok(match s {
        "info" => Level::Info,
        "warning" => Level::Warning,
        "error" => Level::Error,
        other => return Err(corrupt(id, format!("unknown level {other:?}"))),
    })
}

fn ref_kind(kind: RefKind) -> &'static str {
    match kind {
        RefKind::Job => "job",
        RefKind::Task => "task",
        RefKind::Export => "export",
        RefKind::Qc => "qc",
        RefKind::Audit => "audit",
    }
}

fn ref_kind_of(id: &str, s: &str) -> Result<RefKind, StoreError> {
    Ok(match s {
        "job" => RefKind::Job,
        "task" => RefKind::Task,
        "export" => RefKind::Export,
        "qc" => RefKind::Qc,
        "audit" => RefKind::Audit,
        other => return Err(corrupt(id, format!("unknown reference kind {other:?}"))),
    })
}

fn entry_of(row: &tokio_postgres::Row) -> Result<LogEntry, StoreError> {
    let id: String = row.try_get("id").map_err(StoreError::query)?;
    let text = |name: &str| row.try_get::<_, String>(name).map_err(|e| corrupt(&id, format!("{name}: {e}")));
    let kind: Option<String> = row.try_get("ref_kind").map_err(StoreError::query)?;
    let ref_id: Option<String> = row.try_get("ref_id").map_err(StoreError::query)?;
    let reference = match (kind, ref_id) {
        (Some(k), Some(r)) => Some(Reference { kind: ref_kind_of(&id, &k)?, id: r }),
        _ => None,
    };
    let size: i64 = row.try_get("body_size").map_err(StoreError::query)?;
    Ok(LogEntry {
        project_ref: text("project_ref")?,
        ts_ms: row.try_get("ts_ms").map_err(StoreError::query)?,
        source: source_of(&id, &text("source")?)?,
        level: level_of(&id, &text("level")?)?,
        title: text("title")?,
        body: text("body")?,
        body_sha256: text("body_sha256")?,
        overflow: None,
        body_size: usize::try_from(size).map_err(|_| corrupt(&id, "negative body_size"))?,
        reference,
        id,
    })
}

/// A word as a `LIKE` pattern body: `\`, `%` and `_` are literal.
fn like_escape(word: &str) -> String {
    word.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

impl CtxLogStore {
    /// Keep the complete body of a long entry in files under `dir`; without it only the preview is stored.
    #[must_use]
    pub fn with_blobs(mut self, dir: BlobDir) -> Self {
        self.blobs = Some(dir);
        self
    }

    /// The complete body of an entry: the file when it has one, else the stored text (a file that
    /// was swept or never written leaves the preview).
    pub async fn full_body(&self, id: &str) -> Result<Option<String>, StoreError> {
        let Some(e) = self.get(id).await? else { return Ok(None) };
        if e.body_size > e.body.len()
            && let Some(blobs) = &self.blobs
            && let Some(full) = blobs.read(&e.body_sha256)?
        {
            return Ok(Some(full));
        }
        Ok(Some(e.body))
    }

    /// Removes the files no entry points at any more (and their ledger rows); returns how many.
    async fn sweep_blobs(&self) -> Result<usize, StoreError> {
        let Some(blobs) = &self.blobs else { return Ok(0) };
        let client = self.store.client().await?;
        let rows = client
            .query("DELETE FROM ctx.blob b WHERE NOT EXISTS (SELECT 1 FROM ctx.entry e WHERE e.body_sha256 = b.sha256) RETURNING b.sha256", &[])
            .await
            .map_err(StoreError::query)?;
        let mut n = 0;
        for r in &rows {
            let sha: String = r.try_get(0).map_err(StoreError::query)?;
            blobs.remove(&sha)?;
            n += 1;
        }
        Ok(n)
    }

    /// Store `entries` in one transaction; an entry with a known id replaces the old one.
    pub async fn record_batch(&self, entries: &[LogEntry]) -> Result<(), StoreError> {
        if entries.is_empty() {
            return Ok(());
        }
        if let Some(blobs) = &self.blobs {
            for e in entries {
                if let Some(full) = &e.overflow {
                    blobs.put(&e.body_sha256, full)?;
                }
            }
        }
        let mut client = self.store.client().await?;
        let tx = client.transaction().await.map_err(StoreError::query)?;
        for e in entries {
            if self.blobs.is_some() && e.overflow.is_some() {
                tx.execute(
                    "INSERT INTO ctx.blob (sha256, size) VALUES ($1, $2) ON CONFLICT (sha256) DO NOTHING",
                    &[&e.body_sha256, &i64::try_from(e.body_size).unwrap_or(i64::MAX)],
                )
                .await
                .map_err(StoreError::query)?;
            }
            let size = i64::try_from(e.body_size).unwrap_or(i64::MAX);
            let (kind, ref_id) = match &e.reference {
                Some(r) => (Some(ref_kind(r.kind)), Some(r.id.as_str())),
                None => (None, None),
            };
            tx.execute(
                "INSERT INTO ctx.entry (id, project_ref, ts, source, level, title, body, body_sha256, body_size, ref_kind, ref_id) \
                 VALUES ($1::text::uuid, $2, to_timestamp($3::bigint / 1000.0), $4, $5, $6, $7, $8, $9, $10, $11) \
                 ON CONFLICT (id) DO UPDATE SET project_ref = EXCLUDED.project_ref, ts = EXCLUDED.ts, source = EXCLUDED.source, level = EXCLUDED.level, \
                 title = EXCLUDED.title, body = EXCLUDED.body, body_sha256 = EXCLUDED.body_sha256, body_size = EXCLUDED.body_size, \
                 ref_kind = EXCLUDED.ref_kind, ref_id = EXCLUDED.ref_id",
                &[&e.id, &e.project_ref, &e.ts_ms, &e.source.as_str(), &e.level.as_str(), &e.title, &e.body, &e.body_sha256, &size, &kind, &ref_id],
            )
            .await
            .map_err(StoreError::query)?;
        }
        tx.commit().await.map_err(StoreError::query)
    }

    /// Newest first, at most `min(limit, MAX_HITS)` and at least one; every word of the text must occur.
    pub async fn search(&self, q: &Query) -> Result<Vec<LogEntry>, StoreError> {
        let client = self.store.client().await?;
        let folded: bool = client
            .query_one("SELECT to_regprocedure('ctx.fold(text)') IS NOT NULL", &[])
            .await
            .map_err(StoreError::query)?
            .try_get(0)
            .map_err(StoreError::query)?;
        let (hay, fold) = if folded { ("ctx.fold(title || ' ' || body)", "ctx.fold") } else { ("lower(title || ' ' || body)", "lower") };
        let mut sql = format!("SELECT {COLUMNS} FROM ctx.entry WHERE project_ref = $1");
        let mut params: Vec<Box<dyn ToSql + Sync>> = vec![Box::new(q.project_ref.clone())];
        // The clause text is ours; every value is a bound parameter. `$$` is the next placeholder.
        fn push(sql: &mut String, params: &mut Vec<Box<dyn ToSql + Sync>>, clause: &str, value: Box<dyn ToSql + Sync>) {
            params.push(value);
            sql.push_str(&clause.replace("$$", &format!("${}", params.len())));
        }
        if let Some(s) = q.source {
            push(&mut sql, &mut params, " AND source = $$", Box::new(s.as_str().to_owned()));
        }
        if let Some(l) = q.level {
            push(&mut sql, &mut params, " AND level = $$", Box::new(l.as_str().to_owned()));
        }
        if let Some(t) = q.since_ms {
            push(&mut sql, &mut params, " AND ts >= to_timestamp($$::bigint / 1000.0)", Box::new(t));
        }
        if let Some(t) = q.until_ms {
            push(&mut sql, &mut params, " AND ts <= to_timestamp($$::bigint / 1000.0)", Box::new(t));
        }
        for word in q.text.as_deref().unwrap_or_default().split_whitespace() {
            push(&mut sql, &mut params, &format!(" AND {hay} LIKE '%' || {fold}($$::text) || '%'"), Box::new(like_escape(word)));
        }
        push(&mut sql, &mut params, " ORDER BY ts DESC, id DESC LIMIT $$::bigint", Box::new(i64::try_from(q.limit.clamp(1, MAX_HITS)).unwrap_or(1)));
        let refs: Vec<&(dyn ToSql + Sync)> = params.iter().map(AsRef::as_ref).collect();
        let rows = client.query(&sql, &refs).await.map_err(StoreError::query)?;
        rows.iter().map(entry_of).collect()
    }

    /// One entry by id, `None` when there is none.
    pub async fn get(&self, id: &str) -> Result<Option<LogEntry>, StoreError> {
        let client = self.store.client().await?;
        let row = client.query_opt(&format!("SELECT {COLUMNS} FROM ctx.entry WHERE id = $1::text::uuid"), &[&id]).await.map_err(StoreError::query)?;
        row.as_ref().map(entry_of).transpose()
    }

    /// Entries and bytes of a project. `dropped` is the writer's count, not the database's: 0 here.
    pub async fn stats(&self, project_ref: &str) -> Result<Stats, StoreError> {
        let client = self.store.client().await?;
        let row = client
            .query_one(
                "SELECT count(*)::bigint, COALESCE(sum(octet_length(title) + body_size), 0)::bigint FROM ctx.entry WHERE project_ref = $1",
                &[&project_ref],
            )
            .await
            .map_err(StoreError::query)?;
        let (n, b): (i64, i64) = (row.try_get(0).map_err(StoreError::query)?, row.try_get(1).map_err(StoreError::query)?);
        Ok(Stats { entries: usize::try_from(n).unwrap_or(0), bytes: usize::try_from(b).unwrap_or(0), dropped: 0 })
    }

    /// Delete the project's entries older than `before_ms` (all when `None`); returns how many.
    pub async fn purge(&self, project_ref: &str, before_ms: Option<i64>) -> Result<usize, StoreError> {
        let client = self.store.client().await?;
        let n = client
            .execute(
                "DELETE FROM ctx.entry WHERE project_ref = $1 AND ($2::bigint IS NULL OR ts < to_timestamp($2::bigint / 1000.0))",
                &[&project_ref, &before_ms],
            )
            .await
            .map_err(StoreError::query)?;
        self.sweep_blobs().await?;
        Ok(usize::try_from(n).unwrap_or(usize::MAX))
    }

    /// `None` clears the project's own setting (the default applies).
    pub async fn set_retention(&self, project_ref: &str, days: Option<u32>) -> Result<(), StoreError> {
        let client = self.store.client().await?;
        match days {
            None => client.execute("DELETE FROM ctx.retention WHERE project_ref = $1", &[&project_ref]).await.map(|_| ()),
            Some(d) if (1..=MAX_RETENTION_DAYS).contains(&d) => {
                let d = i32::try_from(d).unwrap_or(i32::MAX);
                client
                    .execute(
                        "INSERT INTO ctx.retention (project_ref, days) VALUES ($1, $2) ON CONFLICT (project_ref) DO UPDATE SET days = EXCLUDED.days, updated_at = now()",
                        &[&project_ref, &d],
                    )
                    .await
                    .map(|_| ())
            }
            Some(_) => return Err(StoreError::Query { detail: format!("retention must be between 1 and {MAX_RETENTION_DAYS} days") }),
        }
        .map_err(StoreError::query)
    }

    /// The project's own retention, or [`DEFAULT_RETENTION_DAYS`]. A row without days means "keep
    /// forever": reported as the longest retention.
    pub async fn retention_days(&self, project_ref: &str) -> Result<u32, StoreError> {
        let client = self.store.client().await?;
        let row = client.query_opt("SELECT days FROM ctx.retention WHERE project_ref = $1", &[&project_ref]).await.map_err(StoreError::query)?;
        Ok(match row {
            None => DEFAULT_RETENTION_DAYS,
            Some(r) => r.try_get::<_, Option<i32>>(0).map_err(StoreError::query)?.and_then(|d| u32::try_from(d).ok()).unwrap_or(MAX_RETENTION_DAYS),
        })
    }

    /// Delete what each project's retention has outlived at `now_ms` (a row without days keeps
    /// everything); returns how many.
    pub async fn expire(&self, now_ms: i64) -> Result<usize, StoreError> {
        let client = self.store.client().await?;
        let default = i32::try_from(DEFAULT_RETENTION_DAYS).unwrap_or(30);
        let n = client
            .execute(
                "DELETE FROM ctx.entry e WHERE e.ts < to_timestamp($1::bigint / 1000.0) - make_interval(days => \
                 CASE WHEN EXISTS (SELECT 1 FROM ctx.retention r WHERE r.project_ref = e.project_ref) \
                      THEN (SELECT r.days FROM ctx.retention r WHERE r.project_ref = e.project_ref) ELSE $2::int END)",
                &[&now_ms, &default],
            )
            .await
            .map_err(StoreError::query)?;
        self.sweep_blobs().await?;
        Ok(usize::try_from(n).unwrap_or(usize::MAX))
    }
}
