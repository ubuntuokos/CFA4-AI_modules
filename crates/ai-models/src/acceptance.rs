//! The user's one-time acceptance of a model's terms (MM-F5, plan §7, AC-21; mirrors
//! `ai.license_acceptance` in `cfa4-store`).
//!
//! CFA4 ships no models: the user reads the terms and accepts them once per model, for everywhere or
//! for one project, before the first download. The licence never blocks (owner decision 2026-11-07);
//! only an unclear weights or dataset licence asks for this acceptance. An acceptance belongs to one
//! model and one weight hash: a new revision with another hash needs a new one. The time comes from
//! the caller (Unix seconds), never from this crate.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::hash::Sha256Hex;
use crate::record::{ModelId, ModelRecord};

/// Where an acceptance holds.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Everywhere,
    /// One project, by its reference.
    Project(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acceptance {
    pub accepted_at: u64,
    /// The warning the user saw (kept for the record).
    pub warning: String,
}

/// The weight hash an acceptance is tied to: the first artifact of the record.
pub fn weight_hash(rec: &ModelRecord) -> Option<&Sha256Hex> {
    rec.artifacts.first().map(|a| &a.sha256)
}

/// All acceptances.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acceptances {
    entries: BTreeMap<(String, String, Scope), Acceptance>,
}

impl Acceptances {
    pub fn new() -> Self {
        Self::default()
    }

    fn key(rec: &ModelRecord, scope: Scope) -> Option<(String, String, Scope)> {
        Some((rec.id.as_str().to_owned(), weight_hash(rec)?.as_str().to_owned(), scope))
    }

    /// Records the user's acceptance. Returns `false` (and records nothing) for a record without artifacts.
    pub fn accept(&mut self, rec: &ModelRecord, scope: Scope, accepted_at: u64, warning: &str) -> bool {
        let Some(k) = Self::key(rec, scope) else { return false };
        self.entries.insert(k, Acceptance { accepted_at, warning: warning.chars().take(4096).collect() });
        true
    }

    /// Withdraws one acceptance.
    pub fn revoke(&mut self, rec: &ModelRecord, scope: Scope) -> bool {
        Self::key(rec, scope).is_some_and(|k| self.entries.remove(&k).is_some())
    }

    /// Whether the model's terms are accepted for this project (an everywhere acceptance counts).
    pub fn is_accepted(&self, rec: &ModelRecord, project: Option<&str>) -> bool {
        let hit = |s| Self::key(rec, s).is_some_and(|k| self.entries.contains_key(&k));
        hit(Scope::Everywhere) || project.is_some_and(|p| hit(Scope::Project(p.to_owned())))
    }

    /// Whether the user must still accept before the model is downloaded: an unclear weights or dataset
    /// licence and no acceptance yet. A clear licence needs none.
    pub fn needs_acceptance(&self, rec: &ModelRecord, project: Option<&str>) -> bool {
        !rec.license.warnings().is_empty() && !self.is_accepted(rec, project)
    }

    /// The model ids with an acceptance (for the model list).
    pub fn models(&self) -> Vec<ModelId> {
        let mut v: Vec<_> = self.entries.keys().filter_map(|(m, _, _)| ModelId::new(m).ok()).collect();
        v.dedup();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::license::LicenseText;
    use crate::record::tests::sample;

    fn unclear(id: &str) -> ModelRecord {
        let mut r = sample(id);
        r.license.weights = LicenseText::new("unknown").unwrap();
        r
    }

    #[test]
    fn clear_licence_needs_no_acceptance() {
        assert!(!Acceptances::new().needs_acceptance(&sample("a/b"), None));
    }

    #[test]
    fn unclear_licence_needs_one_acceptance_then_none() {
        let r = unclear("a/b");
        let mut a = Acceptances::new();
        assert!(a.needs_acceptance(&r, None));
        assert!(a.accept(&r, Scope::Everywhere, 1, "terms shown"));
        assert!(!a.needs_acceptance(&r, None) && !a.needs_acceptance(&r, Some("p1")));
    }

    #[test]
    fn project_acceptance_holds_for_that_project_only() {
        let r = unclear("a/b");
        let mut a = Acceptances::new();
        a.accept(&r, Scope::Project("p1".into()), 1, "");
        assert!(a.is_accepted(&r, Some("p1")));
        assert!(!a.is_accepted(&r, Some("p2")) && !a.is_accepted(&r, None));
    }

    #[test]
    fn another_hash_needs_a_new_acceptance() {
        let r = unclear("a/b");
        let mut a = Acceptances::new();
        a.accept(&r, Scope::Everywhere, 1, "");
        let mut r2 = r.clone();
        r2.artifacts[0].sha256 = Sha256Hex::parse(&"b".repeat(64)).unwrap();
        assert!(a.needs_acceptance(&r2, None));
    }

    #[test]
    fn revoke_and_serde_round_trip() {
        let r = unclear("a/b");
        let mut a = Acceptances::new();
        a.accept(&r, Scope::Everywhere, 5, "w");
        let j = serde_json::to_string(&a.entries.iter().map(|(k, v)| (format!("{k:?}"), v.clone())).collect::<Vec<_>>()).unwrap();
        assert!(j.contains("\"accepted_at\":5"));
        assert!(a.revoke(&r, Scope::Everywhere));
        assert!(!a.revoke(&r, Scope::Everywhere) && a.needs_acceptance(&r, None));
    }

    #[test]
    fn record_without_artifacts_cannot_be_accepted() {
        let mut r = unclear("a/b");
        r.artifacts.clear();
        assert!(!Acceptances::new().accept(&r, Scope::Everywhere, 1, ""));
    }
}
