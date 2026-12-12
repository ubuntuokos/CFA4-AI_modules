//! The result envelope of the `skillqa` entry point (`cfa4.skillqa.result/1`).

use serde_json::Value;

/// The schema name the entry point writes.
pub const ENVELOPE_SCHEMA: &str = "cfa4.skillqa.result/1";
/// Largest `detail` text kept (longer text is cut).
pub const MAX_DETAIL: usize = 2000;

/// Failures of the façade. `code()` is the stable English code the GUI translates.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SkillsError {
    /// The entry point answered `ok: false` with this code.
    #[error("{code}: {detail}")]
    Reported { code: String, detail: String },
    #[error("SKILLQA_CRASHED: {0}")]
    Crashed(String),
    #[error("SKILLQA_TIMEOUT: no answer within {0} s")]
    Timeout(u64),
    #[error("SKILLQA_OUTPUT_INVALID: {0}")]
    OutputInvalid(String),
    #[error("SKILL_NOT_FOUND: {0}")]
    NotFound(String),
    #[error("SKILL_INVALID_ID: {0}")]
    BadId(String),
}

impl SkillsError {
    /// The stable code (what the GUI translates).
    pub fn code(&self) -> &str {
        match self {
            Self::Reported { code, .. } => code,
            Self::Crashed(_) => "SKILLQA_CRASHED",
            Self::Timeout(_) => "SKILLQA_TIMEOUT",
            Self::OutputInvalid(_) => "SKILLQA_OUTPUT_INVALID",
            Self::NotFound(_) => "SKILL_NOT_FOUND",
            Self::BadId(_) => "SKILL_INVALID_ID",
        }
    }
}

/// A checked envelope: `ok`, the code and detail when it failed, and the data object.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub ok: bool,
    pub code: Option<String>,
    pub detail: Option<String>,
    pub data: Value,
}

/// Removes control characters and bidirectional overrides, and cuts the text to `limit` characters.
pub fn clean_text(text: &str, limit: usize) -> String {
    text.chars().filter(|c| !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).take(limit).collect()
}

fn code_ok(code: &str) -> bool {
    !code.is_empty() && code.len() <= 64 && code.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

impl Envelope {
    /// Parses and checks one envelope. Anything that does not match the schema is
    /// [`SkillsError::OutputInvalid`].
    pub fn parse(bytes: &[u8]) -> Result<Self, SkillsError> {
        let bad = |m: &str| SkillsError::OutputInvalid(m.to_string());
        let text = std::str::from_utf8(bytes).map_err(|_| bad("the answer is not UTF-8"))?;
        let value: Value = serde_json::from_str(text).map_err(|_| bad("the answer is not one JSON value"))?;
        let obj = value.as_object().ok_or_else(|| bad("the answer is not an object"))?;
        if obj.get("schema").and_then(Value::as_str) != Some(ENVELOPE_SCHEMA) {
            return Err(bad("wrong or missing schema"));
        }
        let ok = obj.get("ok").and_then(Value::as_bool).ok_or_else(|| bad("`ok` is not a boolean"))?;
        let code = match obj.get("code") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if code_ok(s) => Some(s.clone()),
            Some(_) => return Err(bad("`code` is not a stable code")),
        };
        let detail = match obj.get("detail") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(clean_text(s, MAX_DETAIL)),
            Some(_) => return Err(bad("`detail` is not text")),
        };
        if !ok && code.is_none() {
            return Err(bad("a failure without a code"));
        }
        let data = match obj.get("data") {
            None | Some(Value::Null) => Value::Object(serde_json::Map::new()),
            Some(v @ Value::Object(_)) => v.clone(),
            Some(_) => return Err(bad("`data` is not an object")),
        };
        Ok(Self { ok, code, detail, data })
    }

    /// The data of a successful envelope, or the reported failure.
    pub fn into_result(self) -> Result<Value, SkillsError> {
        if self.ok { Ok(self.data) } else { Err(SkillsError::Reported { code: self.code.unwrap_or_default(), detail: self.detail.unwrap_or_default() }) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(s: &str) -> Result<Envelope, SkillsError> {
        Envelope::parse(s.as_bytes())
    }

    #[test]
    fn accepts_a_good_envelope() {
        let e = env(r#"{"schema":"cfa4.skillqa.result/1","ok":true,"code":null,"detail":null,"data":{"a":1}}"#).unwrap();
        assert!(e.ok);
        assert_eq!(e.into_result().unwrap()["a"], 1);
    }

    #[test]
    fn failure_becomes_a_reported_error_with_a_clean_detail() {
        let e = env("{\"schema\":\"cfa4.skillqa.result/1\",\"ok\":false,\"code\":\"GATE_BLOCKED\",\"detail\":\"x\\u001b[2Jy\\u202e\",\"data\":{}}").unwrap();
        let err = e.into_result().unwrap_err();
        assert_eq!(err.code(), "GATE_BLOCKED");
        assert_eq!(err.to_string(), "GATE_BLOCKED: x[2Jy");
    }

    #[test]
    fn rejects_everything_else() {
        for s in [
            "",
            "[]",
            "null",
            "{}",
            r#"{"schema":"other","ok":true}"#,
            r#"{"schema":"cfa4.skillqa.result/1","ok":"yes"}"#,
            r#"{"schema":"cfa4.skillqa.result/1","ok":false}"#,
            r#"{"schema":"cfa4.skillqa.result/1","ok":false,"code":"bad code"}"#,
            r#"{"schema":"cfa4.skillqa.result/1","ok":true,"data":[1]}"#,
            r#"{"schema":"cfa4.skillqa.result/1","ok":true,"detail":5}"#,
        ] {
            assert!(matches!(env(s), Err(SkillsError::OutputInvalid(_))), "{s}");
        }
        assert!(matches!(Envelope::parse(&[0xff, 0xfe]), Err(SkillsError::OutputInvalid(_))));
    }

    #[test]
    fn long_detail_is_cut() {
        let long = "a".repeat(MAX_DETAIL * 2);
        let e = env(&format!(r#"{{"schema":"cfa4.skillqa.result/1","ok":true,"detail":"{long}"}}"#)).unwrap();
        assert_eq!(e.detail.unwrap().chars().count(), MAX_DETAIL);
    }
}
