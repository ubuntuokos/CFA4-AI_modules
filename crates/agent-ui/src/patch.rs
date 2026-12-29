//! JSON Pointer (RFC 6901) and JSON Patch (RFC 6902) over untrusted documents.
//! A patch applies completely or not at all, and can never grow the document
//! past the given bounds (`copy` could otherwise double it on every step).

use serde_json::{Map, Value};

use crate::Limits;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PatchError {
    #[error("path {0} does not resolve")]
    Missing(String),
    #[error("test failed at {0}")]
    Test(String),
    #[error("invalid operation: {0}")]
    Operation(&'static str),
    #[error("document limit exceeded")]
    Limit,
}

/// Whether `s` is a syntactically valid JSON Pointer.
pub fn is_pointer(s: &str) -> bool {
    if !s.is_empty() && !s.starts_with('/') {
        return false;
    }
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return false;
        }
    }
    true
}

/// The unescaped reference tokens of a pointer.
pub fn tokens(pointer: &str) -> Vec<String> {
    pointer.split('/').skip(1).map(|t| t.replace("~1", "/").replace("~0", "~")).collect()
}

fn index(token: &str) -> Option<usize> {
    if token.is_empty() || (token.len() > 1 && token.starts_with('0')) || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    token.parse().ok()
}

/// The approximate serialized size of a value, or `None` past either bound.
pub fn measure(value: &Value, max_bytes: usize, max_depth: usize) -> Option<usize> {
    fn walk(v: &Value, budget: usize, depth: usize) -> Option<usize> {
        let size = match v {
            Value::Null | Value::Bool(_) => 5,
            Value::Number(_) => 16,
            Value::String(s) => s.len().checked_add(2)?,
            Value::Array(a) => {
                let depth = depth.checked_sub(1)?;
                a.iter().try_fold(2usize, |n, v| n.checked_add(walk(v, budget.checked_sub(n)?, depth)?.checked_add(1)?))?
            }
            Value::Object(o) => {
                let depth = depth.checked_sub(1)?;
                o.iter().try_fold(2usize, |n, (k, v)| n.checked_add(walk(v, budget.checked_sub(n)?, depth)?.checked_add(k.len())?.checked_add(4)?))?
            }
        };
        (size <= budget).then_some(size)
    }
    walk(value, max_bytes, max_depth)
}

fn get<'a>(doc: &'a Value, tokens: &[String]) -> Option<&'a Value> {
    tokens.iter().try_fold(doc, |v, t| match v {
        Value::Object(o) => o.get(t),
        Value::Array(a) => a.get(index(t)?),
        _ => None,
    })
}

fn get_mut<'a>(doc: &'a mut Value, tokens: &[String]) -> Option<&'a mut Value> {
    tokens.iter().try_fold(doc, |v, t| match v {
        Value::Object(o) => o.get_mut(t),
        Value::Array(a) => a.get_mut(index(t)?),
        _ => None,
    })
}

fn add(doc: &mut Value, path: &[String], value: Value) -> Option<()> {
    let Some((last, parents)) = path.split_last() else {
        *doc = value;
        return Some(());
    };
    match get_mut(doc, parents)? {
        Value::Object(o) => {
            o.insert(last.clone(), value);
        }
        Value::Array(a) => {
            let at = if last == "-" { a.len() } else { index(last).filter(|i| *i <= a.len())? };
            a.insert(at, value);
        }
        _ => return None,
    }
    Some(())
}

fn remove(doc: &mut Value, path: &[String]) -> Option<Value> {
    let (last, parents) = path.split_last()?;
    match get_mut(doc, parents)? {
        Value::Object(o) => o.remove(last),
        Value::Array(a) => {
            let at = index(last).filter(|i| *i < a.len())?;
            Some(a.remove(at))
        }
        _ => None,
    }
}

/// Apply `ops` to `doc`, atomically.
pub fn apply(doc: &mut Value, ops: &[Value], limits: &Limits) -> Result<(), PatchError> {
    if ops.len() > limits.patch_ops {
        return Err(PatchError::Limit);
    }
    let size = |v: &Value| measure(v, limits.document_bytes, limits.depth).ok_or(PatchError::Limit);
    let mut next = doc.clone();
    // An upper bound of the document size: removals are not subtracted until
    // the bound is reached, then the document is measured again.
    let mut bytes = size(&next)?;
    for op in ops {
        let text = |key: &str| op.get(key).and_then(Value::as_str);
        let pointer = text("path").filter(|p| is_pointer(p)).ok_or(PatchError::Operation("path"))?;
        let path = tokens(pointer);
        let missing = || PatchError::Missing(pointer.into());
        let value = || op.get("value").cloned().ok_or(PatchError::Operation("value"));
        let from = || text("from").filter(|p| is_pointer(p)).ok_or(PatchError::Operation("from"));
        let mut added = 0;
        match text("op") {
            Some("add") => {
                let v = value()?;
                added = size(&v)?;
                add(&mut next, &path, v).ok_or_else(missing)?;
            }
            Some("replace") => {
                let v = value()?;
                added = size(&v)?;
                *get_mut(&mut next, &path).ok_or_else(missing)? = v;
            }
            Some("remove") => {
                remove(&mut next, &path).ok_or_else(missing)?;
            }
            Some("move") => {
                let source = from()?;
                if pointer.strip_prefix(source).is_some_and(|rest| rest.starts_with('/')) {
                    return Err(PatchError::Operation("move into itself"));
                }
                let v = remove(&mut next, &tokens(source)).ok_or_else(|| PatchError::Missing(source.into()))?;
                add(&mut next, &path, v).ok_or_else(missing)?;
            }
            Some("copy") => {
                let source = from()?;
                let v = get(&next, &tokens(source)).cloned().ok_or_else(|| PatchError::Missing(source.into()))?;
                added = size(&v)?;
                add(&mut next, &path, v).ok_or_else(missing)?;
            }
            Some("test") => {
                if get(&next, &path) != Some(&value()?) {
                    return Err(PatchError::Test(pointer.into()));
                }
            }
            _ => return Err(PatchError::Operation("op")),
        }
        bytes = bytes.saturating_add(added).saturating_add(pointer.len());
        if bytes > limits.document_bytes {
            bytes = size(&next)?;
        }
    }
    size(&next)?;
    *doc = next;
    Ok(())
}

/// A2UI `updateDataModel`: set `value` at `pointer`, creating objects on the
/// way; `null` deletes the member.
pub fn set(doc: &mut Value, pointer: &str, value: &Value, limits: &Limits) -> Result<(), PatchError> {
    if !(pointer.is_empty() || pointer.starts_with('/')) || !is_pointer(pointer) {
        return Err(PatchError::Operation("path"));
    }
    // Normalisation: consecutive and trailing slashes collapse.
    let path: Vec<String> = tokens(pointer).into_iter().filter(|t| !t.is_empty()).collect();
    if path.len() > limits.depth {
        return Err(PatchError::Limit);
    }
    let mut next = doc.clone();
    if value.is_null() {
        if path.is_empty() {
            next = Value::Object(Map::new());
        } else {
            remove(&mut next, &path);
        }
    } else if let Some((last, parents)) = path.split_last() {
        let mut at = &mut next;
        for token in parents {
            if !at.is_object() && !at.is_array() {
                *at = Value::Object(Map::new());
            }
            at = match at {
                Value::Object(o) => o.entry(token.clone()).or_insert_with(|| Value::Object(Map::new())),
                Value::Array(a) => index(token).and_then(|i| a.get_mut(i)).ok_or_else(|| PatchError::Missing(pointer.into()))?,
                _ => return Err(PatchError::Missing(pointer.into())),
            };
        }
        if !at.is_object() && !at.is_array() {
            *at = Value::Object(Map::new());
        }
        match at {
            Value::Object(o) => {
                o.insert(last.clone(), value.clone());
            }
            Value::Array(a) => match index(last) {
                Some(i) if i == a.len() => a.push(value.clone()),
                Some(i) => *a.get_mut(i).ok_or_else(|| PatchError::Missing(pointer.into()))? = value.clone(),
                None => return Err(PatchError::Missing(pointer.into())),
            },
            _ => return Err(PatchError::Missing(pointer.into())),
        }
    } else {
        next = value.clone();
    }
    measure(&next, limits.document_bytes, limits.depth).ok_or(PatchError::Limit)?;
    *doc = next;
    Ok(())
}
