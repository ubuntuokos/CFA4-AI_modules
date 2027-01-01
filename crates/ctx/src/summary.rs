//! Summaries that keep what an agent needs to decide its next call: the structure of JSON, and the
//! lines of a log that report a failure.
//!
//! Taken over from the CFA4-editor `crates/ctx` (same owner, GPL-3.0-or-later, CFA4's own code) when
//! that copy was retired; see the reused code register in `docs/licensing.md`.

use serde_json::{Map, Value};

/// How much of a JSON value a skeleton keeps.
#[derive(Clone, Copy)]
struct Shape {
    depth: usize,
    items: usize,
    str_len: usize,
    keys: usize,
}

/// From generous to stingy; the first one whose text fits is used.
const SHAPES: [Shape; 7] = [
    Shape { depth: 8, items: 3, str_len: 80, keys: 64 },
    Shape { depth: 6, items: 2, str_len: 48, keys: 32 },
    Shape { depth: 5, items: 1, str_len: 32, keys: 24 },
    Shape { depth: 4, items: 1, str_len: 24, keys: 16 },
    Shape { depth: 3, items: 0, str_len: 16, keys: 12 },
    Shape { depth: 2, items: 0, str_len: 0, keys: 8 },
    Shape { depth: 1, items: 0, str_len: 0, keys: 4 },
];

fn cut_chars(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => s.get(..i).unwrap_or_default(),
        None => s,
    }
}

fn skeleton(v: &Value, sh: Shape, depth: usize) -> Value {
    match v {
        Value::String(s) => {
            let n = s.chars().count();
            if n > sh.str_len { Value::String(format!("{}…({n} chars)", cut_chars(s, sh.str_len))) } else { v.clone() }
        }
        Value::Array(a) => {
            if depth >= sh.depth {
                return Value::String(format!("[{} items]", a.len()));
            }
            let mut out: Vec<Value> = a.iter().take(sh.items).map(|x| skeleton(x, sh, depth + 1)).collect();
            if a.len() > sh.items {
                out.push(Value::String(format!("…+{} more items (of {})", a.len() - sh.items, a.len())));
            }
            Value::Array(out)
        }
        Value::Object(m) => {
            if depth >= sh.depth {
                return Value::String(format!("{{{} keys}}", m.len()));
            }
            let mut out = Map::new();
            for (k, x) in m.iter().take(sh.keys) {
                out.insert(k.clone(), skeleton(x, sh, depth + 1));
            }
            if m.len() > sh.keys {
                out.insert("…".into(), Value::String(format!("+{} more keys (of {})", m.len() - sh.keys, m.len())));
            }
            Value::Object(out)
        }
        _ => v.clone(),
    }
}

/// The skeletons of `v`, from the most to the least detailed. The caller takes the first one whose
/// final text fits.
pub(crate) fn skeletons(v: &Value) -> impl Iterator<Item = Value> + '_ {
    SHAPES.into_iter().map(move |sh| skeleton(v, sh, 0))
}

/// One line that says what was left out, for when even the stingiest skeleton does not fit.
pub(crate) fn stub(v: Option<&Value>) -> Value {
    let what = match v {
        Some(Value::Array(a)) => format!("array of {} items", a.len()),
        Some(Value::Object(m)) => format!("object with {} keys", m.len()),
        _ => "text".to_string(),
    };
    Value::String(format!("{what}; read the reference for the content"))
}

/// A line that reports a failure: such lines always make it into a text summary.
pub(crate) fn is_important(line: &str) -> bool {
    const MARKS: [&str; 12] = ["error", "panic", "fail", "fatal", "exception", "exit code", "exit status", "exited", "abort", "denied", "hiba", "traceback"];
    let l = line.to_lowercase();
    MARKS.iter().any(|m| l.contains(m))
}

const LINE_CAP: usize = 240;

/// Control characters other than tab become `?`; a long line is cut with its size.
fn clean_line(line: &str) -> String {
    let line = line.trim_end_matches(['\n', '\r']);
    let mut s: String = line.chars().map(|c| if c.is_control() && c != '\t' { '?' } else { c }).collect();
    if s.len() > LINE_CAP {
        let total = s.len();
        let mut cut = LINE_CAP;
        while cut > 0 && !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str(&format!("…(+{} bytes)", total - cut));
    }
    s
}

/// The head, the tail and every important line of `text` in at most `avail` bytes, with markers
/// that say how many lines were left out between the parts.
pub(crate) fn text_excerpt(text: &str, avail: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let n = lines.len();
    let mut keep = vec![false; n];
    let (head_b, tail_b, imp_b) = (avail / 5, avail * 3 / 10, avail * 4 / 10);

    let mut take = |range: &mut dyn Iterator<Item = usize>, budget: usize, only_important: bool| {
        let mut used = 0usize;
        for i in range {
            let Some(l) = lines.get(i) else { continue };
            if keep.get(i).copied().unwrap_or(true) || (only_important && !is_important(l)) {
                continue;
            }
            let c = clean_line(l).len() + 1;
            if used + c > budget {
                if only_important {
                    continue; // a shorter important line may still fit
                }
                break;
            }
            used += c;
            if let Some(k) = keep.get_mut(i) {
                *k = true;
            }
        }
    };
    take(&mut (0..n), head_b, false);
    take(&mut (0..n).rev(), tail_b, false);
    // important lines: the first ones and the last ones share the budget
    take(&mut (0..n), imp_b / 2, true);
    take(&mut (0..n).rev(), imp_b / 2, true);

    let mut out = String::new();
    let mut skipped = 0usize;
    let mut skipped_bytes = 0usize;
    let flush = |out: &mut String, skipped: &mut usize, bytes: &mut usize| {
        if *skipped > 0 {
            out.push_str(&format!("[… {} lines, {} bytes omitted …]\n", skipped, bytes));
            *skipped = 0;
            *bytes = 0;
        }
    };
    for (i, l) in lines.iter().enumerate() {
        if keep.get(i).copied().unwrap_or(false) {
            flush(&mut out, &mut skipped, &mut skipped_bytes);
            out.push_str(&clean_line(l));
            out.push('\n');
        } else {
            skipped += 1;
            skipped_bytes += l.len() + 1;
        }
    }
    flush(&mut out, &mut skipped, &mut skipped_bytes);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_long_array_keeps_its_length_and_the_keys_of_its_items() {
        let v = json!({"tracks": [{"id": 1, "clips": (0..500).map(|i| json!({"id": i, "name": "x".repeat(200)})).collect::<Vec<_>>()}]});
        let s = skeletons(&v).find(|s| serde_json::to_string(s).unwrap().len() <= 2000).unwrap();
        let t = serde_json::to_string(&s).unwrap();
        assert!(t.contains("more items (of 500)"), "{t}");
        assert!(t.contains("\"name\""));
    }

    #[test]
    fn important_lines_survive_a_long_log() {
        let mut log: Vec<String> = (0..5000).map(|i| format!("frame {i} ok")).collect();
        log[2500] = "thread 'render' panicked at src/x.rs:1".into();
        log[3100] = "ERROR: export failed".into();
        log.push("exit code: 3".into());
        let out = text_excerpt(&log.join("\n"), 1500);
        assert!(out.len() <= 1600, "{}", out.len());
        for must in ["panicked", "ERROR: export failed", "exit code: 3", "frame 0 ok"] {
            assert!(out.contains(must), "{must} missing in {out}");
        }
        assert!(out.contains("lines,"));
    }

    #[test]
    fn control_characters_and_long_lines_are_neutralised() {
        let out = text_excerpt(&format!("a\u{1b}[31mb\n{}\n", "z".repeat(5000)), 4000);
        assert!(!out.contains('\u{1b}'));
        assert!(out.len() < 600, "{}", out.len());
        assert!(out.contains("bytes)"));
    }

    #[test]
    fn empty_text_is_empty() {
        assert_eq!(text_excerpt("", 100), "");
    }
}
