//! The durable work log's contract (CFA4-APP-CONTEXT-MODE-001, C2-2): the entry model, the
//! redactor, the [`CtxBackend`] trait and the in-memory fallback [`MemoryCtxLog`].
//!
//! Pure logic: no database, no I/O, no clock (the caller passes `ts_ms`) and no id generator
//! (the caller passes a UUIDv7 string). The PostgreSQL backend lives in `cfa4-store` and must
//! pass the same contract tests as [`MemoryCtxLog`].

use std::collections::HashMap;

use sha2::{Digest as _, Sha256};

/// Longest title, in bytes (the `ctx.entry` column allows 512 characters).
pub const MAX_TITLE: usize = 512;
/// Longest body, in bytes; a longer body is cut at a character boundary (the column allows 65 536).
pub const MAX_BODY: usize = 65_536;
/// The redactor refuses input larger than this: bounded work, and nothing is stored (fail-closed).
pub const MAX_REDACT_INPUT: usize = 1 << 20;
/// Days an entry lives when the project has no own retention.
pub const DEFAULT_RETENTION_DAYS: u32 = 30;
/// Longest retention a project may set, in days.
pub const MAX_RETENTION_DAYS: u32 = 3650;
/// Hits one search returns at most.
pub const MAX_HITS: usize = 200;
/// Entries the in-memory log keeps; more are dropped and counted, never blocked on.
pub const MEMORY_CAPACITY: usize = 10_000;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LogError {
    #[error("the entry has no title")]
    EmptyTitle,
    #[error("the entry has no project")]
    EmptyProject,
    #[error("redaction failed, nothing was stored: {0}")]
    Redaction(String),
    #[error("no log entry {0}")]
    NotFound(String),
    #[error("retention must be between 1 and {MAX_RETENTION_DAYS} days")]
    BadRetention,
    #[error("the log is full, the entry was dropped")]
    Full,
    #[error("log backend failed: {0}")]
    Backend(String),
}

/// Where an entry comes from (the `source` column).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Event,
    Job,
    Task,
    Export,
    Qc,
    Tool,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Job => "job",
            Self::Task => "task",
            Self::Export => "export",
            Self::Qc => "qc",
            Self::Tool => "tool",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warning,
    Error,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// What a reference points at (the `ref_kind` column). The log links, it never copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Job,
    Task,
    Export,
    Qc,
    Audit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub kind: RefKind,
    pub id: String,
}

/// One log entry. Build it with [`LogEntry::new`]: the text is redacted and bounded there, so a
/// backend only ever sees redacted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    /// UUIDv7, made by the caller.
    pub id: String,
    pub project_ref: String,
    pub ts_ms: i64,
    pub source: Source,
    pub level: Level,
    pub title: String,
    pub body: String,
    /// SHA-256 of the redacted body, lowercase hex.
    pub body_sha256: String,
    /// Size of the complete redacted body; `body` holds at most [`MAX_BODY`] bytes of it.
    pub body_size: usize,
    /// The complete redacted body when it is longer than [`MAX_BODY`]: a durable backend keeps it in
    /// a file named by `body_sha256`, a memory log keeps only `body`.
    pub overflow: Option<String>,
    pub reference: Option<Reference>,
}

impl LogEntry {
    /// Validates, redacts and bounds the text. A redaction failure is an error: the entry is
    /// not made, so it can never be stored (fail-closed).
    pub fn new(
        id: impl Into<String>,
        project_ref: impl Into<String>,
        ts_ms: i64,
        source: Source,
        level: Level,
        title: &str,
        body: &str,
    ) -> Result<Self, LogError> {
        let project_ref = project_ref.into();
        if project_ref.trim().is_empty() {
            return Err(LogError::EmptyProject);
        }
        let title = cut(&redact(title)?, MAX_TITLE);
        if title.trim().is_empty() {
            return Err(LogError::EmptyTitle);
        }
        let full = redact(body)?;
        let body_sha256 = hex(&Sha256::digest(full.as_bytes()));
        let body_size = full.len();
        let (body, overflow) = if full.len() > MAX_BODY { (cut(&full, MAX_BODY), Some(full)) } else { (full, None) };
        Ok(Self { id: id.into(), project_ref, ts_ms, source, level, title, body_size, body, body_sha256, overflow, reference: None })
    }

    #[must_use]
    pub fn with_reference(mut self, kind: RefKind, id: impl Into<String>) -> Self {
        self.reference = Some(Reference { kind, id: id.into() });
        self
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// At most `max` bytes, cut at a character boundary.
fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default().to_owned()
}

/// A typed search: the agent never sends raw SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub project_ref: String,
    /// Words that must all occur, ignoring case and accents. `None`: no text filter.
    pub text: Option<String>,
    pub source: Option<Source>,
    pub level: Option<Level>,
    pub since_ms: Option<i64>,
    pub until_ms: Option<i64>,
    pub limit: usize,
}

impl Query {
    pub fn new(project_ref: impl Into<String>) -> Self {
        Self { project_ref: project_ref.into(), text: None, source: None, level: None, since_ms: None, until_ms: None, limit: 50 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub entries: usize,
    pub bytes: usize,
    /// Entries refused because the log was full or the backend was away.
    pub dropped: u64,
}

/// The durable log. Implemented by the in-memory fallback and, in `cfa4-store`, by PostgreSQL.
pub trait CtxBackend: Send {
    fn record(&mut self, entry: LogEntry) -> Result<(), LogError>;
    /// Newest first, at most `min(limit, MAX_HITS)`, at least one.
    fn search(&self, query: &Query) -> Result<Vec<LogEntry>, LogError>;
    fn get(&self, id: &str) -> Result<LogEntry, LogError>;
    fn stats(&self, project_ref: &str) -> Result<Stats, LogError>;
    /// Deletes the project's entries older than `before_ms` (all when `None`); returns how many.
    fn purge(&mut self, project_ref: &str, before_ms: Option<i64>) -> Result<usize, LogError>;
    /// `None` clears the project's own setting (the default applies).
    fn set_retention(&mut self, project_ref: &str, days: Option<u32>) -> Result<(), LogError>;
    fn retention_days(&self, project_ref: &str) -> Result<u32, LogError>;
    /// Deletes what each project's retention has outlived at `now_ms`; returns how many.
    fn expire(&mut self, now_ms: i64) -> Result<usize, LogError>;
}

/// In-memory log: the fallback without a server, and the reference for the contract tests.
#[derive(Debug)]
pub struct MemoryCtxLog {
    entries: Vec<LogEntry>,
    retention: HashMap<String, u32>,
    capacity: usize,
    dropped: u64,
}

impl Default for MemoryCtxLog {
    fn default() -> Self {
        Self::new(MEMORY_CAPACITY)
    }
}

impl MemoryCtxLog {
    pub fn new(capacity: usize) -> Self {
        Self { entries: Vec::new(), retention: HashMap::new(), capacity, dropped: 0 }
    }
}

impl CtxBackend for MemoryCtxLog {
    fn record(&mut self, entry: LogEntry) -> Result<(), LogError> {
        if self.entries.len() >= self.capacity {
            self.dropped = self.dropped.saturating_add(1);
            return Err(LogError::Full);
        }
        // A repeated id replaces the entry (an idempotent retry). Memory keeps the preview only.
        self.entries.retain(|e| e.id != entry.id);
        self.entries.push(LogEntry { overflow: None, ..entry });
        Ok(())
    }

    fn search(&self, q: &Query) -> Result<Vec<LogEntry>, LogError> {
        let words: Vec<String> = q.text.as_deref().map(|t| t.split_whitespace().map(fold).collect()).unwrap_or_default();
        let mut hits: Vec<&LogEntry> = self
            .entries
            .iter()
            .filter(|e| e.project_ref == q.project_ref)
            .filter(|e| q.source.is_none_or(|s| s == e.source))
            .filter(|e| q.level.is_none_or(|l| l == e.level))
            .filter(|e| q.since_ms.is_none_or(|t| e.ts_ms >= t))
            .filter(|e| q.until_ms.is_none_or(|t| e.ts_ms <= t))
            .filter(|e| {
                let hay = fold(&format!("{} {}", e.title, e.body));
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .collect();
        hits.sort_by(|a, b| b.ts_ms.cmp(&a.ts_ms).then_with(|| b.id.cmp(&a.id)));
        Ok(hits.into_iter().take(q.limit.clamp(1, MAX_HITS)).cloned().collect())
    }

    fn get(&self, id: &str) -> Result<LogEntry, LogError> {
        self.entries.iter().find(|e| e.id == id).cloned().ok_or_else(|| LogError::NotFound(id.to_owned()))
    }

    fn stats(&self, project_ref: &str) -> Result<Stats, LogError> {
        let own = self.entries.iter().filter(|e| e.project_ref == project_ref);
        let (entries, bytes) = own.fold((0usize, 0usize), |(n, b), e| (n.saturating_add(1), b.saturating_add(e.title.len()).saturating_add(e.body_size)));
        Ok(Stats { entries, bytes, dropped: self.dropped })
    }

    fn purge(&mut self, project_ref: &str, before_ms: Option<i64>) -> Result<usize, LogError> {
        let before = self.entries.len();
        self.entries.retain(|e| !(e.project_ref == project_ref && before_ms.is_none_or(|t| e.ts_ms < t)));
        Ok(before.saturating_sub(self.entries.len()))
    }

    fn set_retention(&mut self, project_ref: &str, days: Option<u32>) -> Result<(), LogError> {
        match days {
            None => {
                self.retention.remove(project_ref);
            }
            Some(d) if (1..=MAX_RETENTION_DAYS).contains(&d) => {
                self.retention.insert(project_ref.to_owned(), d);
            }
            Some(_) => return Err(LogError::BadRetention),
        }
        Ok(())
    }

    fn retention_days(&self, project_ref: &str) -> Result<u32, LogError> {
        Ok(self.retention.get(project_ref).copied().unwrap_or(DEFAULT_RETENTION_DAYS))
    }

    fn expire(&mut self, now_ms: i64) -> Result<usize, LogError> {
        const DAY_MS: i64 = 86_400_000;
        let before = self.entries.len();
        let retention = &self.retention;
        self.entries.retain(|e| {
            let days = i64::from(retention.get(&e.project_ref).copied().unwrap_or(DEFAULT_RETENTION_DAYS));
            e.ts_ms >= now_ms.saturating_sub(days.saturating_mul(DAY_MS))
        });
        Ok(before.saturating_sub(self.entries.len()))
    }
}

/// A UUIDv7 string: 48 bits of `ts_ms`, the low 12 bits of `counter` (so entries of one millisecond
/// keep their order), and 62 bits taken from a hash of all three inputs. The caller keeps `counter`
/// rising within a process and picks a `salt` that differs between processes.
pub fn uuid_v7(ts_ms: u64, counter: u64, salt: u64) -> String {
    let mut h = Sha256::new();
    h.update(ts_ms.to_be_bytes());
    h.update(counter.to_be_bytes());
    h.update(salt.to_be_bytes());
    let d = h.finalize();
    let tail = d.first_chunk::<8>().map_or(0, |b| u64::from_be_bytes(*b)) & 0x3fff_ffff_ffff_ffff | 0x8000_0000_0000_0000;
    let (time, rand_a) = (ts_ms & 0xffff_ffff_ffff, counter & 0xfff);
    format!("{:08x}-{:04x}-7{:03x}-{:04x}-{:012x}", time >> 16, time & 0xffff, rand_a, tail >> 48, tail & 0xffff_ffff_ffff)
}

/// Lowercase and without accents, like the PostgreSQL `ctx.fold` (`lower(unaccent(..))`).
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ő' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'ű' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            'ý' | 'ÿ' => 'y',
            other => other,
        })
        .collect()
}

const SECRET_NAMES: &[&str] = &["password", "passwd", "pwd", "secret", "token", "api_key", "apikey", "api-key", "access_key", "authorization"];
const TOKEN_PREFIXES: &[&str] = &["sk-", "ghp_", "gho_", "ghs_", "github_pat_", "xoxb-", "xoxp-", "xoxa-", "akia", "hf_"];
const MASK: &str = "***";

/// Masks API keys, tokens, passwords, e-mail addresses and the user name of home directories.
/// It does not protect against content secrets (transcripts, script text): see the plan, §6.
pub fn redact(input: &str) -> Result<String, LogError> {
    if input.len() > MAX_REDACT_INPUT {
        return Err(LogError::Redaction(format!("input of {} bytes is over the {MAX_REDACT_INPUT} byte limit", input.len())));
    }
    let mut out = String::with_capacity(input.len());
    let mut mask_next = false;
    let mut rest = input;
    while !rest.is_empty() {
        let ws = rest.len() - rest.trim_start_matches(char::is_whitespace).len();
        let (space, tail) = rest.split_at(ws);
        out.push_str(space);
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        let (word, after) = tail.split_at(end);
        rest = after;
        if word.is_empty() {
            continue;
        }
        if mask_next {
            mask_next = false;
            out.push_str(MASK);
            continue;
        }
        out.push_str(&redact_word(word, &mut mask_next));
    }
    Ok(redact_home(&out))
}

fn is_secret_name(key: &str) -> bool {
    let key = key.trim_matches(|c: char| c == '"' || c == '\'' || c == '-' || c == '{' || c == ',').to_lowercase();
    SECRET_NAMES.iter().any(|n| key.ends_with(n))
}

fn redact_word(word: &str, mask_next: &mut bool) -> String {
    if let Some((key, value)) = word.split_once('=')
        && is_secret_name(key)
        && !value.is_empty()
    {
        return format!("{key}={MASK}");
    }
    let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
    let lower = bare.to_lowercase();
    if lower == "bearer" || (word.ends_with(':') && is_secret_name(&lower)) || (word.ends_with('=') && is_secret_name(&lower)) {
        *mask_next = true;
        return word.to_owned();
    }
    if bare.len() >= 12 && TOKEN_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return word.replacen(bare, MASK, 1);
    }
    if let Some(at) = bare.find('@')
        && at > 0
        && bare.get(at + 1..).is_some_and(|d| d.contains('.') && !d.starts_with('.') && !d.ends_with('.'))
    {
        return word.replacen(bare, "***@***", 1);
    }
    word.to_owned()
}

/// `/home/<name>/…` becomes `/home/~/…`.
fn redact_home(s: &str) -> String {
    const HOME: &str = "/home/";
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(HOME) {
        let (head, tail) = rest.split_at(i + HOME.len());
        out.push_str(head);
        let name_end = tail.find(|c: char| c == '/' || c.is_whitespace() || c == '"' || c == '\'').unwrap_or(tail.len());
        if name_end > 0 {
            out.push('~');
        }
        rest = tail.get(name_end..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, ts: i64, title: &str, body: &str) -> LogEntry {
        LogEntry::new(id, "/p/a.fcproj", ts, Source::Event, Level::Info, title, body).expect("entry")
    }

    #[test]
    fn redaction_masks_secrets_and_keeps_the_rest() {
        let r = redact("login with password=hunter2 and token: abc123 then Bearer eyJhbGciOi.x.y, key sk-ABCDEF0123456789 mail kovacs.anna@example.hu path /home/anna/Videók/a.mp4").expect("redact");
        let secrets = ["hunter2", "abc123", "eyJhbGciOi", "sk-ABCDEF0123456789", "kovacs.anna", "/home/anna/"];
        // the failure message names the position, never the value
        for (i, secret) in secrets.iter().enumerate() {
            assert!(!r.contains(secret), "secret #{i} survived redaction");
        }
        assert!(r.contains("password=***") && r.contains("/home/~/Videók/a.mp4") && r.contains("***@***"), "{r}");
        assert!(r.contains("login with") && r.contains("then Bearer ***"), "{r}");
    }

    #[test]
    fn ordinary_text_is_not_touched() {
        let s = "Export failed: clip 12 at 00:01:02 (a@b is not an address, 10 > 3)\n  indented";
        assert_eq!(redact(s).expect("redact"), s);
    }

    #[test]
    fn the_redactor_refuses_oversized_input_and_no_entry_is_made() {
        let big = "x".repeat(MAX_REDACT_INPUT + 1);
        assert!(matches!(redact(&big), Err(LogError::Redaction(_))));
        assert!(matches!(LogEntry::new("1", "/p", 0, Source::Tool, Level::Info, "t", &big), Err(LogError::Redaction(_))));
    }

    #[test]
    fn an_entry_is_validated_and_bounded() {
        assert_eq!(LogEntry::new("1", "/p", 0, Source::Tool, Level::Info, "  ", "b"), Err(LogError::EmptyTitle));
        assert_eq!(LogEntry::new("1", " ", 0, Source::Tool, Level::Info, "t", "b"), Err(LogError::EmptyProject));
        let e = LogEntry::new("1", "/p", 0, Source::Tool, Level::Info, &"é".repeat(400), &"ő".repeat(40_000)).expect("entry");
        assert!(e.title.len() <= MAX_TITLE && e.body.len() <= MAX_BODY);
        // the preview is cut, the complete body is kept for a durable backend and measured and hashed whole
        let full = "ő".repeat(40_000);
        assert_eq!((e.body_size, e.overflow.as_deref()), (full.len(), Some(full.as_str())));
        assert_eq!(e.body_sha256.len(), 64);
        let small = LogEntry::new("2", "/p", 0, Source::Tool, Level::Info, "t", "short").expect("entry");
        assert_eq!((small.body_size, small.overflow), (5, None));
    }

    #[test]
    fn search_ignores_case_and_accents_and_needs_every_word() {
        let mut log = MemoryCtxLog::default();
        log.record(entry("a", 10, "Árvíztűrő mappa", "útvonal /Projektek/Élő")).expect("a");
        log.record(entry("b", 20, "Export failed", "disk full")).expect("b");
        let mut q = Query::new("/p/a.fcproj");
        q.text = Some("ARVIZTURO elo".into());
        assert_eq!(log.search(&q).expect("search").iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a"]);
        q.text = Some("export missing".into());
        assert!(log.search(&q).expect("search").is_empty());
        q.text = None;
        let all = log.search(&q).expect("search");
        assert_eq!(all.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["b", "a"], "newest first");
        assert!(log.search(&Query::new("/other")).expect("search").is_empty(), "other project");
    }

    #[test]
    fn filters_and_limit_work() {
        let mut log = MemoryCtxLog::default();
        for i in 0..5 {
            let lvl = if i % 2 == 0 { Level::Error } else { Level::Info };
            log.record(LogEntry::new(format!("{i}"), "/p", i, Source::Job, lvl, "t", "b").expect("entry")).expect("record");
        }
        let mut q = Query::new("/p");
        q.level = Some(Level::Error);
        assert_eq!(log.search(&q).expect("s").len(), 3);
        q.since_ms = Some(1);
        q.until_ms = Some(3);
        assert_eq!(log.search(&q).expect("s").len(), 1);
        let mut q = Query::new("/p");
        q.limit = 0;
        assert_eq!(log.search(&q).expect("s").len(), 1, "limit is at least one");
        q.limit = 2;
        assert_eq!(log.search(&q).expect("s").len(), 2);
        q.source = Some(Source::Qc);
        assert!(log.search(&q).expect("s").is_empty());
    }

    #[test]
    fn get_stats_purge_and_a_repeated_id() {
        let mut log = MemoryCtxLog::default();
        log.record(entry("a", 1, "t", "one")).expect("a");
        log.record(entry("a", 2, "t", "two")).expect("a again");
        assert_eq!(log.get("a").expect("get").body, "two");
        assert_eq!(log.get("zz"), Err(LogError::NotFound("zz".into())));
        assert_eq!(log.stats("/p/a.fcproj").expect("stats").entries, 1);
        log.record(entry("b", 5, "t", "x")).expect("b");
        assert_eq!(log.purge("/p/a.fcproj", Some(3)).expect("purge"), 1);
        assert_eq!(log.purge("/p/a.fcproj", None).expect("purge all"), 1);
        assert_eq!(log.stats("/p/a.fcproj").expect("stats").entries, 0);
    }

    #[test]
    fn retention_defaults_validates_and_expires() {
        const DAY: i64 = 86_400_000;
        let mut log = MemoryCtxLog::default();
        assert_eq!(log.retention_days("/p/a.fcproj").expect("days"), DEFAULT_RETENTION_DAYS);
        assert_eq!(log.set_retention("/p/a.fcproj", Some(0)), Err(LogError::BadRetention));
        assert_eq!(log.set_retention("/p/a.fcproj", Some(MAX_RETENTION_DAYS + 1)), Err(LogError::BadRetention));
        log.record(entry("old", 0, "t", "b")).expect("old");
        log.record(entry("new", 40 * DAY, "t", "b")).expect("new");
        assert_eq!(log.expire(45 * DAY).expect("expire"), 1, "30 days by default");
        log.set_retention("/p/a.fcproj", Some(1)).expect("set");
        assert_eq!(log.expire(45 * DAY).expect("expire"), 1);
        log.set_retention("/p/a.fcproj", None).expect("clear");
        assert_eq!(log.retention_days("/p/a.fcproj").expect("days"), DEFAULT_RETENTION_DAYS);
    }

    #[test]
    fn a_full_log_drops_and_counts_instead_of_blocking() {
        let mut log = MemoryCtxLog::new(2);
        log.record(entry("a", 1, "t", "b")).expect("a");
        log.record(entry("b", 2, "t", "b")).expect("b");
        assert_eq!(log.record(entry("c", 3, "t", "b")), Err(LogError::Full));
        let s = log.stats("/p/a.fcproj").expect("stats");
        assert_eq!((s.entries, s.dropped), (2, 1));
    }

    #[test]
    fn a_uuid_v7_has_its_version_and_variant_and_sorts_by_time_then_counter() {
        let a = uuid_v7(1_700_000_000_000, 1, 9);
        let b = uuid_v7(1_700_000_000_000, 2, 9);
        let c = uuid_v7(1_700_000_000_001, 0, 9);
        for u in [&a, &b, &c] {
            assert_eq!(u.len(), 36);
            assert_eq!(u.as_bytes().get(14), Some(&b'7'), "{u}");
            assert!(matches!(u.as_bytes().get(19), Some(b'8' | b'9' | b'a' | b'b')), "{u}");
        }
        assert!(a < b && b < c);
        assert_ne!(uuid_v7(5, 1, 1), uuid_v7(5, 1, 2), "another process, another id");
        assert_eq!(uuid_v7(u64::MAX, u64::MAX, u64::MAX).len(), 36, "any input is fine");
    }

    #[test]
    fn references_are_kept() {
        let e = entry("a", 1, "t", "b").with_reference(RefKind::Audit, "evt-9");
        let mut log = MemoryCtxLog::default();
        log.record(e).expect("record");
        assert_eq!(log.get("a").expect("get").reference, Some(Reference { kind: RefKind::Audit, id: "evt-9".into() }));
    }
}
