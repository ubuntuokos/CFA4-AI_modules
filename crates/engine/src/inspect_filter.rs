//! `sequence.inspect` projection and paging (CFA4-APP-CONTEXT-MODE-001 C1b): an agent asks for the
//! fields, tracks and time range it needs and pages through the clips, instead of reading the
//! whole sequence (417 KB for 200 clips). Without any of these parameters the answer is unchanged.

use serde_json::{Map, Value};

use crate::{Result, commands::bad};

const CMD: &str = "sequence.inspect";
/// The most clips one page returns, whatever `limit` asks for.
pub const MAX_LIMIT: usize = 10_000;

/// A whole number from `v` (integer, or an integer-valued float); anything else is `None`.
fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_f64().filter(|f| f.is_finite() && f.fract() == 0.0 && f.abs() < 9.0e15).map(|f| f as i64))
}

fn count(p: &Value, k: &str) -> Result<Option<usize>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match int(v).and_then(|n| usize::try_from(n).ok()) {
            Some(n) => Ok(Some(n)),
            None => Err(bad(CMD, format!("`{k}` must be a whole number, 0 or more"))),
        },
    }
}

fn names(p: &Value, k: &str) -> Result<Option<Vec<String>>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(CMD, format!("`{k}` must be a list of names"))))
            .collect::<Result<Vec<_>>>()
            .map(Some),
        Some(_) => Err(bad(CMD, format!("`{k}` must be a list of names"))),
    }
}

/// `range`: `{"start": t, "end": t}` or `[t, t]` in ticks; `end` is exclusive.
fn range(p: &Value) -> Result<Option<(i64, i64)>> {
    let r = match p.get("range") {
        None | Some(Value::Null) => return Ok(None),
        Some(r) => r,
    };
    let (a, b) = match r {
        Value::Array(a) if a.len() == 2 => (int(&a[0]), int(&a[1])),
        Value::Object(o) => (o.get("start").and_then(int), o.get("end").and_then(int)),
        _ => (None, None),
    };
    match (a, b) {
        (Some(a), Some(b)) if a <= b => Ok(Some((a, b))),
        _ => Err(bad(CMD, "`range` must be {\"start\": ticks, \"end\": ticks} (or [start, end]) with start <= end")),
    }
}

fn overlaps(o: &Value, r: (i64, i64)) -> bool {
    let start = o.get("start").and_then(Value::as_i64).unwrap_or(0);
    let end = o.get("end").and_then(Value::as_i64).unwrap_or_else(|| start.saturating_add(o.get("duration").and_then(Value::as_i64).unwrap_or(0)));
    // a zero-length thing (a marker) counts when it lies inside the range
    if end <= start { start >= r.0 && start < r.1 } else { start < r.1 && end > r.0 }
}

fn keep_keys(o: &mut Map<String, Value>, keep: &[String]) {
    o.retain(|k, _| keep.iter().any(|f| f == k));
}

/// Apply `fields`, `itemFields`, `track`, `range`, `limit` and `offset` of `p` to `js`, the full
/// answer of `sequence.inspect`. `track` names a track id or "V1" / "A2", or a list of them.
pub fn apply(mut js: Value, p: &Value) -> Result<Value> {
    let fields = names(p, "fields")?;
    let item_fields = names(p, "itemFields")?;
    let tracks = match p.get("track") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(a.clone()),
        Some(v) => Some(vec![v.clone()]),
    };
    let rng = range(p)?;
    let (limit, offset) = (count(p, "limit")?, count(p, "offset")?);
    if fields.is_none() && item_fields.is_none() && tracks.is_none() && rng.is_none() && limit.is_none() && offset.is_none() {
        return Ok(js);
    }
    let Some(root) = js.as_object_mut() else { return Ok(js) };
    for (k, list) in [("fields", &fields), ("itemFields", &item_fields)] {
        let Some(list) = list else { continue };
        let known: Vec<String> = if k == "fields" {
            root.keys().cloned().collect()
        } else {
            root.get("video")
                .and_then(|v| v.get(0))
                .and_then(|t| t.get("items"))
                .and_then(|i| i.get(0))
                .and_then(Value::as_object)
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default()
        };
        if let Some(bad_name) = list.iter().find(|n| !known.is_empty() && !known.contains(n)) {
            return Err(bad(CMD, format!("unknown `{k}` entry `{bad_name}`; known: {}", known.join(", "))));
        }
    }
    // tracks: keep the named ones
    if let Some(wanted) = &tracks {
        let mut ids = Vec::new();
        for w in wanted {
            let mut found = None;
            if let Some(n) = w.as_u64() {
                found = Some(n);
            } else if let Some(s) = w.as_str() {
                let mut ch = s.chars();
                let key = match ch.next() {
                    Some('v' | 'V') => "video",
                    Some('a' | 'A') => "audio",
                    _ => "",
                };
                let idx = ch.as_str().parse::<usize>().ok().and_then(|n| n.checked_sub(1));
                found = idx.and_then(|i| root.get(key)?.get(i)?.get("id")?.as_u64());
            }
            ids.push(found.ok_or_else(|| bad(CMD, format!("no track {w} in this sequence (`track`)")))?);
        }
        if !ids.iter().all(|id| {
            ["video", "audio"].iter().any(|k| root.get(*k).and_then(Value::as_array).is_some_and(|a| a.iter().any(|t| t["id"].as_u64() == Some(*id))))
        }) {
            return Err(bad(CMD, "a `track` is not in this sequence"));
        }
        for k in ["video", "audio"] {
            if let Some(a) = root.get_mut(k).and_then(Value::as_array_mut) {
                a.retain(|t| t["id"].as_u64().is_some_and(|id| ids.contains(&id)));
            }
        }
    }
    // range: clips, transitions and markers that overlap it
    if let Some(r) = rng {
        for k in ["video", "audio"] {
            for t in root.get_mut(k).and_then(Value::as_array_mut).into_iter().flatten() {
                for list in ["items", "transitions"] {
                    if let Some(a) = t.get_mut(list).and_then(Value::as_array_mut) {
                        a.retain(|o| overlaps(o, r));
                    }
                }
            }
        }
        if let Some(a) = root.get_mut("markers").and_then(Value::as_array_mut) {
            a.retain(|o| overlaps(o, r));
        }
    }
    // paging over the clips in document order: video tracks, then audio tracks
    let total: usize =
        ["video", "audio"].iter().filter_map(|k| root.get(*k)?.as_array()).flatten().filter_map(|t| t.get("items")?.as_array()).map(Vec::len).sum();
    let paged = limit.is_some() || offset.is_some();
    let (off, lim) = (offset.unwrap_or(0), limit.unwrap_or(MAX_LIMIT).min(MAX_LIMIT));
    let mut seen = 0usize;
    let mut returned = 0usize;
    if paged {
        for k in ["video", "audio"] {
            for t in root.get_mut(k).and_then(Value::as_array_mut).into_iter().flatten() {
                if let Some(a) = t.get_mut("items").and_then(Value::as_array_mut) {
                    a.retain(|_| {
                        let i = seen;
                        seen = seen.saturating_add(1);
                        let keep = i >= off && i - off < lim;
                        returned += usize::from(keep);
                        keep
                    });
                }
            }
        }
    }
    if let Some(keep) = &item_fields {
        for k in ["video", "audio"] {
            for t in root.get_mut(k).and_then(Value::as_array_mut).into_iter().flatten() {
                for i in t.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten() {
                    if let Some(o) = i.as_object_mut() {
                        let mut keys = keep.clone();
                        keys.push("clip".into());
                        keep_keys(o, &keys);
                    }
                }
            }
        }
    }
    if let Some(keep) = &fields {
        let mut keys = keep.clone();
        keys.push("id".into());
        keep_keys(root, &keys);
    }
    if paged {
        root.insert(
            "page".into(),
            serde_json::json!({"total": total, "offset": off, "limit": lim, "returned": returned, "more": off.saturating_add(returned) < total}),
        );
    }
    Ok(js)
}
