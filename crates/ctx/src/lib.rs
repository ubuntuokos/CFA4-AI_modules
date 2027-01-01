//! # cfa4-ctx
//!
//! Context Mode core (plan `CFA4-APP-CONTEXT-MODE-001` 1.0 §4.1, 1.1 FINAL): keeps large tool
//! outputs out of an agent's context window. A result under the byte budget passes unchanged;
//! above it the caller gets a small digest plus a `ctx://` handle, and the full text stays in a
//! bounded in-memory store that can be read back page by page.
//!
//! Pure logic: no database, no I/O, no `unsafe`. Every size is attacker-sized input: the store is
//! bounded in bytes and entries, the digest in depth, width and length, paging is checked.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod log;
mod summary;
pub use log::{
    CtxBackend, DEFAULT_RETENTION_DAYS, Level, LogEntry, LogError, MAX_BODY, MAX_HITS, MAX_REDACT_INPUT, MAX_RETENTION_DAYS, MAX_TITLE, MEMORY_CAPACITY,
    MemoryCtxLog, Query, RefKind, Reference, Source, Stats, fold, redact, uuid_v7,
};

use std::collections::HashMap;

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

/// URI scheme of a stored output.
pub const SCHEME: &str = "ctx://";
/// Smallest budget accepted (bytes); below this a digest cannot even carry its handle.
pub const MIN_BUDGET: usize = 256;
/// Largest budget accepted (bytes).
pub const MAX_BUDGET: usize = 16 << 20;
/// Default total size of the handle store.
pub const DEFAULT_STORE_BYTES: usize = 64 << 20;
/// Most outputs the store keeps at once.
pub const MAX_ENTRIES: usize = 256;
/// Most bytes one page read returns.
pub const MAX_PAGE: usize = 1 << 20;

/// Head and tail kept of an error or plain-text output.
const EDGE: usize = 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CtxError {
    #[error("budget must be between {MIN_BUDGET} and {MAX_BUDGET} bytes, got {0}")]
    BadBudget(usize),
    #[error("not a ctx reference: {0}")]
    BadRef(String),
    #[error("no stored output {0} (never stored, or evicted)")]
    NotFound(String),
    #[error("output of {0} bytes is larger than the whole store")]
    TooLarge(usize),
}

/// How a tool output is treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Parses as JSON: digest is the shape of the value.
    Json,
    /// Log or prose: head and tail.
    Text,
    /// A failure: head and tail, never reduced to a bare handle (no lost errors).
    Error,
}

/// Decide the kind of an output. An error result is always [`Kind::Error`].
pub fn classify(is_error: bool, text: &str) -> Kind {
    if is_error {
        Kind::Error
    } else if matches!(text.trim_start().as_bytes().first(), Some(b'{' | b'[')) && serde_json::from_str::<Value>(text).is_ok() {
        Kind::Json
    } else {
        Kind::Text
    }
}

/// A byte budget for one tool output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget(usize);

impl Budget {
    pub fn new(bytes: usize) -> Result<Self, CtxError> {
        if (MIN_BUDGET..=MAX_BUDGET).contains(&bytes) { Ok(Self(bytes)) } else { Err(CtxError::BadBudget(bytes)) }
    }
    pub fn bytes(self) -> usize {
        self.0
    }
}

/// Handle of a stored output: `ctx://<16 hex>` (first 8 bytes of the SHA-256 of the text).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CtxRef(String);

impl CtxRef {
    fn of(text: &str) -> Self {
        let h = Sha256::digest(text.as_bytes());
        Self(h.iter().take(8).fold(String::with_capacity(16), |mut s, b| {
            s.push_str(&format!("{b:02x}"));
            s
        }))
    }
    /// Parse `ctx://<id>` or a bare `<id>`; an optional `?query` is ignored.
    pub fn parse(s: &str) -> Result<Self, CtxError> {
        let id = s.strip_prefix(SCHEME).unwrap_or(s);
        let id = id.split(['?', '#']).next().unwrap_or("");
        if id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
            Ok(Self(id.to_string()))
        } else {
            Err(CtxError::BadRef(s.chars().take(64).collect()))
        }
    }
    pub fn id(&self) -> &str {
        &self.0
    }
    pub fn uri(&self) -> String {
        format!("{SCHEME}{}", self.0)
    }
}

/// One page of a stored output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub text: String,
    /// Byte offset the page really starts at (moved back to a character boundary).
    pub offset: usize,
    pub total: usize,
    /// Offset of the next page, `None` at the end.
    pub next: Option<usize>,
}

struct Entry {
    text: String,
    used: u64,
}

/// Bounded in-memory handle store, least recently used out first.
pub struct MemoryCtxStore {
    max_bytes: usize,
    bytes: usize,
    clock: u64,
    map: HashMap<String, Entry>,
}

impl MemoryCtxStore {
    pub fn new(max_bytes: usize) -> Self {
        Self { max_bytes, bytes: 0, clock: 0, map: HashMap::new() }
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    fn tick(&mut self) -> u64 {
        self.clock = self.clock.saturating_add(1);
        self.clock
    }

    /// Store `text`, evicting the least recently used outputs to make room. The same text gets
    /// the same handle and is stored once.
    pub fn put(&mut self, text: &str) -> Result<CtxRef, CtxError> {
        if text.len() > self.max_bytes {
            return Err(CtxError::TooLarge(text.len()));
        }
        let r = CtxRef::of(text);
        let now = self.tick();
        if let Some(e) = self.map.get_mut(r.id()) {
            e.used = now;
            return Ok(r);
        }
        while (self.bytes.saturating_add(text.len()) > self.max_bytes || self.map.len() >= MAX_ENTRIES) && self.evict_one() {}
        self.bytes = self.bytes.saturating_add(text.len());
        self.map.insert(r.id().to_string(), Entry { text: text.to_string(), used: now });
        Ok(r)
    }

    fn evict_one(&mut self) -> bool {
        let Some(oldest) = self.map.iter().min_by_key(|(_, e)| e.used).map(|(k, _)| k.clone()) else { return false };
        if let Some(e) = self.map.remove(&oldest) {
            self.bytes = self.bytes.saturating_sub(e.text.len());
        }
        true
    }

    /// Read `limit` bytes (at most [`MAX_PAGE`]) from `offset`, on character boundaries.
    pub fn get(&mut self, r: &CtxRef, offset: usize, limit: usize) -> Result<Page, CtxError> {
        let now = self.tick();
        let e = self.map.get_mut(r.id()).ok_or_else(|| CtxError::NotFound(r.uri()))?;
        e.used = now;
        let total = e.text.len();
        let start = floor_boundary(&e.text, offset.min(total));
        let end = floor_boundary(&e.text, start.saturating_add(limit.clamp(1, MAX_PAGE)).min(total));
        // a single character wider than the limit: take it whole rather than return nothing
        let end = if end == start && start < total { ceil_boundary(&e.text, start + 1) } else { end };
        Ok(Page { text: e.text.get(start..end).unwrap_or_default().to_string(), offset: start, total, next: (end < total).then_some(end) })
    }
}

fn floor_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// What to send the agent in place of an output.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Within budget (or not text): unchanged.
    Pass,
    /// Replace the output by `text`; `stored` is the handle when the full output was kept.
    Digest { text: String, stored: Option<CtxRef> },
}

/// Apply `budget` to one text output. Returns [`Outcome::Pass`] when `text` fits.
pub fn apply(budget: Budget, store: &mut MemoryCtxStore, is_error: bool, text: &str) -> Outcome {
    if text.len() <= budget.bytes() {
        return Outcome::Pass;
    }
    let kind = classify(is_error, text);
    let stored = store.put(text).ok();
    let head = match &stored {
        Some(r) => {
            json!({"ctx": r.uri(), "bytes": text.len(), "kind": kind_name(kind), "read": "ctx_get or resources/read with this uri; offset and limit page it"})
        }
        None => json!({"bytes": text.len(), "kind": kind_name(kind), "stored": false, "note": "too large to keep; only this digest is available"}),
    };
    let fits = |preview: &Value| json!({"digest": head, "preview": preview}).to_string().len() <= budget.bytes();
    let body = match kind {
        // the most detailed skeleton that still fits: every key of the top levels, the counts left out
        Kind::Json => match serde_json::from_str::<Value>(text) {
            Ok(v) => summary::skeletons(&v).find(|s| fits(s)).unwrap_or_else(|| summary::stub(Some(&v))),
            Err(_) => Value::Null,
        },
        // a log: head, tail and every error, panic, failure and exit-code line
        Kind::Text | Kind::Error if text.lines().nth(1).is_some() => {
            let mut avail = budget.bytes();
            let mut found = None;
            for _ in 0..16 {
                let ex = Value::String(summary::text_excerpt(text, avail));
                if fits(&ex) {
                    found = Some(ex);
                    break;
                }
                avail = avail * 3 / 4;
            }
            found.unwrap_or_else(|| edges(text, budget.bytes()))
        }
        Kind::Text | Kind::Error => edges(text, budget.bytes()),
    };
    let mut out = json!({"digest": head, "preview": body}).to_string();
    if out.len() > budget.bytes() {
        out = json!({"digest": head}).to_string();
    }
    if out.len() > budget.bytes() {
        // budget below the handle itself: keep the handle, it is the only way back
        out = match &stored {
            Some(r) => r.uri(),
            None => clip(&format!("[{} bytes, not stored] ", text.len()), budget.bytes()).to_string(),
        };
    }
    Outcome::Digest { text: out, stored }
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Json => "json",
        Kind::Text => "text",
        Kind::Error => "error",
    }
}

fn clip(s: &str, max: usize) -> &str {
    s.get(..floor_boundary(s, max)).unwrap_or("")
}

/// Head and tail of a text, each at most [`EDGE`] bytes and together within a third of `budget`.
fn edges(text: &str, budget: usize) -> Value {
    let each = EDGE.min(budget / 3);
    let head = clip(text, each);
    let tail_start = ceil_boundary(text, text.len().saturating_sub(each).max(head.len()));
    json!({"head": head, "tail": text.get(tail_start..).unwrap_or(""), "omittedBytes": tail_start.saturating_sub(head.len())})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;

    fn big_json(n: usize) -> String {
        json!({"clips": (0..n).map(|i| json!({"id": i, "name": format!("clip-{i}"), "path": "/media/".repeat(10)})).collect::<Vec<_>>(), "name": "seq"})
            .to_string()
    }

    #[test]
    fn under_budget_passes_unchanged() {
        let mut s = MemoryCtxStore::new(1 << 20);
        let b = Budget::new(1000).unwrap();
        assert_eq!(apply(b, &mut s, false, "{\"a\":1}"), Outcome::Pass);
        assert_eq!(apply(b, &mut s, true, &"x".repeat(1000)), Outcome::Pass);
        assert!(s.is_empty());
    }

    #[test]
    fn json_over_budget_gets_a_small_digest_and_a_handle() {
        let mut s = MemoryCtxStore::new(1 << 20);
        let b = Budget::new(2000).unwrap();
        let text = big_json(500);
        let Outcome::Digest { text: d, stored } = apply(b, &mut s, false, &text) else { panic!("expected digest") };
        assert!(d.len() <= 2000 && d.len() < text.len() / 10, "{} vs {}", d.len(), text.len());
        let r = stored.unwrap();
        assert!(d.contains(&r.uri()) && d.contains("more items (of 500)"), "{d}");
        let page = s.get(&r, 0, usize::MAX).unwrap();
        assert_eq!(page.text.len(), page.total.min(MAX_PAGE));
    }

    #[test]
    fn an_error_keeps_its_head_and_tail() {
        let mut s = MemoryCtxStore::new(1 << 20);
        let b = Budget::new(4000).unwrap();
        let text = format!("FIRST-LINE {} LAST-LINE", "pad ".repeat(5000));
        let Outcome::Digest { text: d, .. } = apply(b, &mut s, true, &text) else { panic!("expected digest") };
        assert!(d.contains("FIRST-LINE") && d.contains("LAST-LINE") && d.contains("\"kind\":\"error\""));
    }

    #[test]
    fn tiny_budget_and_tiny_store_never_return_nothing() {
        let mut s = MemoryCtxStore::new(10);
        let Outcome::Digest { text: d, .. } = apply(Budget::new(MIN_BUDGET).unwrap(), &mut s, true, &"e".repeat(100_000)) else { panic!("expected digest") };
        assert!(!d.is_empty() && d.len() <= MIN_BUDGET);
    }

    #[test]
    fn tiny_budget_still_returns_the_way_back() {
        let mut s = MemoryCtxStore::new(1 << 20);
        let b = Budget::new(MIN_BUDGET).unwrap();
        let Outcome::Digest { text: d, stored } = apply(b, &mut s, true, &"e".repeat(100_000)) else { panic!("expected digest") };
        assert!(d.len() <= MIN_BUDGET && d.contains(&stored.unwrap().id().to_string()));
    }

    #[test]
    fn too_large_for_the_store_is_digested_without_a_handle() {
        let mut s = MemoryCtxStore::new(500);
        let Outcome::Digest { text: d, stored } = apply(Budget::new(300).unwrap(), &mut s, false, &"y".repeat(600)) else { panic!("expected digest") };
        assert!(stored.is_none() && d.contains("\"stored\":false"));
    }

    #[test]
    fn paging_is_exact_and_character_safe() {
        let mut s = MemoryCtxStore::new(1 << 20);
        let text = "árvíztűrő tükörfúrógép ".repeat(40);
        let r = s.put(&text).unwrap();
        let mut got = String::new();
        let mut at = 0;
        loop {
            let p = s.get(&r, at, 7).unwrap();
            got.push_str(&p.text);
            match p.next {
                Some(n) => at = n,
                None => break,
            }
        }
        assert_eq!(got, text);
        assert_eq!(s.get(&r, usize::MAX, 10).unwrap().text, "");
        assert_eq!(s.get(&r, 1, 0).unwrap().offset, 0);
    }

    #[test]
    fn lru_evicts_the_oldest_and_respects_both_bounds() {
        let mut s = MemoryCtxStore::new(100);
        let a = s.put(&"a".repeat(40)).unwrap();
        let b = s.put(&"b".repeat(40)).unwrap();
        s.get(&a, 0, 1).unwrap(); // a is now newer than b
        let c = s.put(&"c".repeat(40)).unwrap();
        assert!(s.get(&b, 0, 1).is_err() && s.get(&a, 0, 1).is_ok() && s.get(&c, 0, 1).is_ok());
        assert!(s.bytes() <= 100);
        let mut many = MemoryCtxStore::new(usize::MAX / 2);
        for i in 0..(MAX_ENTRIES * 2) {
            many.put(&i.to_string()).unwrap();
        }
        assert_eq!(many.len(), MAX_ENTRIES);
    }

    #[test]
    fn same_text_same_handle_stored_once() {
        let mut s = MemoryCtxStore::new(1 << 20);
        assert_eq!(s.put("hello").unwrap(), s.put("hello").unwrap());
        assert_eq!((s.len(), s.bytes()), (1, 5));
    }

    #[test]
    fn refs_parse_strictly() {
        let r = CtxRef::of("x");
        assert_eq!(CtxRef::parse(&r.uri()).unwrap(), r);
        assert_eq!(CtxRef::parse(&format!("{}?offset=3", r.uri())).unwrap(), r);
        for bad in ["", "ctx://", "ctx://zz", "ctx://0123456789ABCDEF", "ctx://0123456789abcdef0", "../etc/passwd"] {
            assert!(CtxRef::parse(bad).is_err(), "{bad}");
        }
        assert!(Budget::new(0).is_err() && Budget::new(MAX_BUDGET + 1).is_err());
    }

    #[test]
    fn hostile_shapes_stay_bounded() {
        let deep = format!("{}1{}", "[".repeat(100), "]".repeat(100));
        let mut s = MemoryCtxStore::new(1 << 20);
        let wide = json!((0..10_000).map(|i| (format!("k{i}"), json!("v".repeat(500)))).collect::<Map<_, _>>()).to_string();
        for t in [deep, wide, "{\"unterminated".repeat(1000), "é".repeat(5000)] {
            if let Outcome::Digest { text, .. } = apply(Budget::new(1500).unwrap(), &mut s, false, &t) {
                assert!(text.len() <= 1500);
            }
        }
    }

    #[test]
    fn a_multi_line_log_keeps_its_error_lines() {
        let mut s = MemoryCtxStore::new(1 << 20);
        let mut lines: Vec<String> = (0..5000).map(|i| format!("frame {i} ok")).collect();
        lines[2500] = "thread 'render' panicked at src/x.rs:1".into();
        lines[3100] = "ERROR: export failed".into();
        lines.push("exit code: 3".into());
        let Outcome::Digest { text: d, .. } = apply(Budget::new(2000).unwrap(), &mut s, false, &lines.join("\n")) else { panic!("expected digest") };
        assert!(d.len() <= 2000, "{}", d.len());
        for must in ["panicked", "export failed", "exit code: 3", "frame 0 ok"] {
            assert!(d.contains(must), "{must} missing in {d}");
        }
    }

    proptest::proptest! {
        /// Whatever the text: it passes unchanged within the budget, or the digest fits the budget.
        #[test]
        fn any_text_fits_or_passes(text in "\\PC{0,6000}", is_error in proptest::bool::ANY) {
            let mut s = MemoryCtxStore::new(1 << 20);
            let b = Budget::new(MIN_BUDGET).unwrap();
            match apply(b, &mut s, is_error, &text) {
                Outcome::Pass => proptest::prop_assert!(text.len() <= MIN_BUDGET),
                Outcome::Digest { text: d, .. } => proptest::prop_assert!(d.len() <= MIN_BUDGET),
            }
        }
    }
}
