// SPDX-License-Identifier: GPL-3.0-or-later
//! The evidence-backed validation report `cfa4.validation-report/v1`
//! (plan `CFA4-ORCHESTRATION-WORKFORCE-001` 16A.4).
//!
//! A report is untrusted step output: it is size-bounded, strictly parsed and its declared
//! verdict must follow from its checks. [`ValidationReport::assess`] then applies the
//! independence rule, which can only lower a verdict, never raise it.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::WorkforceError;
use crate::scan::{is_sha256_hex, reject_injection, scan_json};

/// Schema id a report carries.
pub const VALIDATION_SCHEMA: &str = "cfa4.validation-report/v1";
/// Largest accepted report.
pub const MAX_REPORT_BYTES: usize = 256 * 1024;
/// Most checks and most unchecked points one report may carry.
pub const MAX_CHECKS: usize = 256;

/// Result of one check or of a whole report. `SKIP` is never a success.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ValidationVerdict {
    Pass,
    Fail,
    Warn,
    /// A person has to decide.
    Ask,
    /// Not applicable or could not run.
    Skip,
}

impl ValidationVerdict {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Warn => "WARN",
            Self::Ask => "ASK",
            Self::Skip => "SKIP",
        }
    }

    /// Order used to combine verdicts: a higher rank wins.
    pub(crate) fn rank(self) -> u8 {
        match self {
            Self::Skip => 0,
            Self::Pass => 1,
            Self::Warn => 2,
            Self::Ask => 3,
            Self::Fail => 4,
        }
    }
}

/// What a check looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckType {
    Technical,
    Format,
    Picture,
    Audio,
    Content,
    Temporal,
    Requirement,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutorKind {
    Engine,
    Model,
}

/// Who ran a check or produced a result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Executor {
    pub kind: ExecutorKind,
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationCheck {
    pub id: String,
    #[serde(rename = "type")]
    pub check_type: CheckType,
    pub executor: Executor,
    pub mandatory: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<Value>,
    /// Where to look, for example a timecode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    pub verdict: ValidationVerdict,
}

/// The result that was checked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidatedOutput {
    pub asset: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationReport {
    pub schema: String,
    pub output: ValidatedOutput,
    pub checks: Vec<ValidationCheck>,
    /// What was not looked at.
    #[serde(default)]
    pub unchecked: Vec<String>,
    pub verdict: ValidationVerdict,
}

/// A report after the independence rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assessment {
    pub verdict: ValidationVerdict,
    /// Check ids whose model claim could not be accepted as verified.
    pub unverified: Vec<String>,
}

impl ValidationReport {
    /// Parses and validates a report; fail-closed on anything unexpected.
    pub fn parse_json(bytes: &[u8]) -> Result<Self, WorkforceError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(WorkforceError::TooLarge);
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        scan_json(&value, bytes.len(), MAX_REPORT_BYTES)?;
        let report: Self = serde_json::from_value(value).map_err(|e| WorkforceError::Parse(e.to_string()))?;
        report.validate()?;
        Ok(report)
    }

    pub fn validate(&self) -> Result<(), WorkforceError> {
        if self.schema != VALIDATION_SCHEMA {
            return Err(WorkforceError::Version(self.schema.clone()));
        }
        text("output.asset", &self.output.asset)?;
        if !is_sha256_hex(&self.output.sha256) {
            return Err(WorkforceError::Field("output.sha256"));
        }
        if self.checks.is_empty() {
            return Err(WorkforceError::Field("checks"));
        }
        if self.checks.len() > MAX_CHECKS || self.unchecked.len() > MAX_CHECKS {
            return Err(WorkforceError::Limit("checks"));
        }
        let mut seen = BTreeSet::new();
        for check in &self.checks {
            text("check.id", &check.id)?;
            text("executor.name", &check.executor.name)?;
            text("executor.version", &check.executor.version)?;
            if let Some(evidence) = &check.evidence {
                text("check.evidence", evidence)?;
            }
            for value in [&check.measured, &check.threshold].into_iter().flatten() {
                match value {
                    Value::Object(_) | Value::Array(_) => return Err(WorkforceError::Field("check.value")),
                    Value::String(s) => text("check.value", s)?,
                    _ => {}
                }
            }
            if !seen.insert((check.id.as_str(), check.executor.name.as_str(), check.executor.version.as_str())) {
                return Err(WorkforceError::Field("check.duplicate"));
            }
        }
        for point in &self.unchecked {
            text("unchecked", point)?;
        }
        if combine(&self.checks, |c| c.verdict) != self.verdict {
            return Err(WorkforceError::Field("verdict"));
        }
        Ok(())
    }

    /// Applies the independence rule: a model check counts only with evidence and only when a
    /// different model produced the result. Otherwise its pass is at most `ASK`.
    /// `producer` is what the caller knows produced the result, not what the report says.
    pub fn assess(&self, producer: Option<&Executor>) -> Assessment {
        let producer_model = producer.filter(|p| p.kind == ExecutorKind::Model).map(|p| p.name.as_str());
        let accepted = |check: &ValidationCheck| {
            let claim = matches!(check.verdict, ValidationVerdict::Pass | ValidationVerdict::Warn);
            let unproven = check.executor.kind == ExecutorKind::Model && (check.evidence.is_none() || producer_model == Some(check.executor.name.as_str()));
            if claim && unproven { ValidationVerdict::Ask } else { check.verdict }
        };
        let unverified: BTreeSet<&str> = self.checks.iter().filter(|c| accepted(c) != c.verdict).map(|c| c.id.as_str()).collect();
        Assessment { verdict: combine(&self.checks, accepted), unverified: unverified.into_iter().map(ToOwned::to_owned).collect() }
    }
}

/// The verdict of a set of checks. Executors that disagree about one check give `ASK` (no
/// majority vote); a mandatory check that was skipped gives at least `ASK`.
fn combine(checks: &[ValidationCheck], verdict_of: impl Fn(&ValidationCheck) -> ValidationVerdict) -> ValidationVerdict {
    let mut by_id: BTreeMap<&str, Vec<&ValidationCheck>> = BTreeMap::new();
    for check in checks {
        by_id.entry(check.id.as_str()).or_default().push(check);
    }
    let mut total = ValidationVerdict::Skip;
    for group in by_id.values() {
        let verdicts: Vec<ValidationVerdict> = group.iter().map(|c| verdict_of(c)).collect();
        let passed = verdicts.iter().any(|v| matches!(v, ValidationVerdict::Pass | ValidationVerdict::Warn));
        let failed = verdicts.contains(&ValidationVerdict::Fail);
        let mut worst =
            if passed && failed { ValidationVerdict::Ask } else { verdicts.iter().copied().max_by_key(|v| v.rank()).unwrap_or(ValidationVerdict::Skip) };
        let skipped_mandatory = group.iter().any(|c| c.mandatory && verdict_of(c) == ValidationVerdict::Skip);
        if skipped_mandatory && worst.rank() < ValidationVerdict::Ask.rank() {
            worst = ValidationVerdict::Ask;
        }
        if worst.rank() > total.rank() {
            total = worst;
        }
    }
    total
}

fn text(field: &'static str, value: &str) -> Result<(), WorkforceError> {
    if value.is_empty() || value.chars().count() > crate::limits::MAX_TEXT_CHARS {
        return Err(WorkforceError::Field(field));
    }
    reject_injection(field, value)
}
