//! Allowlisted condition AST. No shell, script or unbounded expression is evaluated.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::WorkforceError;
use crate::limits::{MAX_CONDITION_DEPTH, MAX_CONDITION_NODES};
use crate::scan::reject_injection;

/// Operators F1 may evaluate. Anything else is refused.
pub const ALLOWED_OPERATORS: &[&str] = &["eq", "ne", "in", "contains", "gt", "gte", "lt", "lte", "exists", "and", "or", "not"];

/// A declarative condition. Tagged by `op`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Condition {
    Eq { path: String, value: Value },
    Ne { path: String, value: Value },
    In { path: String, values: Vec<Value> },
    Contains { path: String, value: Value },
    Gt { path: String, value: Value },
    Gte { path: String, value: Value },
    Lt { path: String, value: Value },
    Lte { path: String, value: Value },
    Exists { path: String },
    And { args: Vec<Condition> },
    Or { args: Vec<Condition> },
    Not { arg: Box<Condition> },
}

impl Condition {
    /// Parses a condition from JSON, rejecting unknown operators before serde maps them.
    pub fn parse_json(text: &str) -> Result<Self, WorkforceError> {
        let value: Value = serde_json::from_str(text).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        reject_unknown_ops(&value)?;
        let condition: Self = serde_json::from_value(value).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        condition.validate()?;
        Ok(condition)
    }

    /// Validates paths, bounds and injection markers.
    pub fn validate(&self) -> Result<(), WorkforceError> {
        let mut nodes = 0usize;
        self.walk(0, &mut nodes)
    }

    fn walk(&self, depth: usize, nodes: &mut usize) -> Result<(), WorkforceError> {
        if depth > MAX_CONDITION_DEPTH {
            return Err(WorkforceError::Limit("condition_depth"));
        }
        *nodes = nodes.saturating_add(1);
        if *nodes > MAX_CONDITION_NODES {
            return Err(WorkforceError::Limit("condition_nodes"));
        }
        match self {
            Self::Eq { path, value }
            | Self::Ne { path, value }
            | Self::Contains { path, value }
            | Self::Gt { path, value }
            | Self::Gte { path, value }
            | Self::Lt { path, value }
            | Self::Lte { path, value } => {
                check_path(path)?;
                check_value(value)
            }
            Self::In { path, values } => {
                check_path(path)?;
                if values.len() > crate::limits::MAX_LIST {
                    return Err(WorkforceError::Limit("condition_in"));
                }
                for value in values {
                    check_value(value)?;
                }
                Ok(())
            }
            Self::Exists { path } => check_path(path),
            Self::And { args } | Self::Or { args } => {
                if args.is_empty() {
                    return Err(WorkforceError::Field("condition.args"));
                }
                for arg in args {
                    arg.walk(depth.saturating_add(1), nodes)?;
                }
                Ok(())
            }
            Self::Not { arg } => arg.walk(depth.saturating_add(1), nodes),
        }
    }

    /// Evaluates the condition against a JSON object. Missing paths are `false` except for `exists`.
    pub fn evaluate(&self, state: &Value) -> Result<bool, WorkforceError> {
        self.validate()?;
        let bytes = serde_json::to_vec(state).map(|v| v.len()).unwrap_or(crate::limits::MAX_STATE_BYTES);
        crate::scan::scan_json(state, bytes, crate::limits::MAX_STATE_BYTES)?;
        self.eval(state)
    }

    fn eval(&self, state: &Value) -> Result<bool, WorkforceError> {
        match self {
            Self::Eq { path, value } => Ok(lookup(state, path) == Some(value)),
            Self::Ne { path, value } => Ok(lookup(state, path) != Some(value)),
            Self::In { path, values } => Ok(lookup(state, path).is_some_and(|found| values.iter().any(|v| v == found))),
            Self::Contains { path, value } => Ok(contains(lookup(state, path), value)),
            Self::Gt { path, value } => cmp(lookup(state, path), value, |o| o.is_gt()),
            Self::Gte { path, value } => cmp(lookup(state, path), value, |o| o.is_gt() || o.is_eq()),
            Self::Lt { path, value } => cmp(lookup(state, path), value, |o| o.is_lt()),
            Self::Lte { path, value } => cmp(lookup(state, path), value, |o| o.is_lt() || o.is_eq()),
            Self::Exists { path } => Ok(lookup(state, path).is_some()),
            Self::And { args } => {
                for arg in args {
                    if !arg.eval(state)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Self::Or { args } => {
                for arg in args {
                    if arg.eval(state)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Self::Not { arg } => Ok(!arg.eval(state)?),
        }
    }
}

fn reject_unknown_ops(value: &Value) -> Result<(), WorkforceError> {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(op)) = map.get("op")
                && !ALLOWED_OPERATORS.contains(&op.as_str())
            {
                return Err(WorkforceError::ConditionOperator(op.clone()));
            }
            for child in map.values() {
                reject_unknown_ops(child)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                reject_unknown_ops(item)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn check_path(path: &str) -> Result<(), WorkforceError> {
    if path.is_empty() || path.len() > crate::limits::MAX_ID_CHARS {
        return Err(WorkforceError::Field("condition.path"));
    }
    reject_injection("condition.path", path)?;
    if !path.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-') {
        return Err(WorkforceError::Field("condition.path"));
    }
    Ok(())
}

fn check_value(value: &Value) -> Result<(), WorkforceError> {
    match value {
        Value::String(text) => reject_injection("condition.value", text),
        Value::Array(items) => {
            for item in items {
                check_value(item)?;
            }
            Ok(())
        }
        Value::Object(_) => Err(WorkforceError::Field("condition.value")),
        _ => Ok(()),
    }
}

fn lookup<'a>(state: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = state;
    for part in path.split('.') {
        current = current.get(part)?;
    }
    Some(current)
}

fn contains(found: Option<&Value>, needle: &Value) -> bool {
    match found {
        Some(Value::Array(items)) => items.iter().any(|item| item == needle),
        Some(Value::String(text)) => needle.as_str().is_some_and(|n| text.contains(n)),
        _ => false,
    }
}

fn cmp(found: Option<&Value>, expected: &Value, pred: impl Fn(std::cmp::Ordering) -> bool) -> Result<bool, WorkforceError> {
    let Some(found) = found else {
        return Ok(false);
    };
    match (found.as_f64(), expected.as_f64()) {
        (Some(a), Some(b)) => Ok(a.partial_cmp(&b).is_some_and(pred)),
        _ => match (found.as_str(), expected.as_str()) {
            (Some(a), Some(b)) => Ok(pred(a.cmp(b))),
            _ => Err(WorkforceError::Field("condition.compare")),
        },
    }
}
