//! The user's approval to run a model for a module (CFA4-NVIDIA-BUILD-MODEL-MANAGER-001 plan 1.8, D4, F3).
//!
//! This is a record of its own, not the licence acceptance ([`crate::acceptance`]) and not a model
//! state: `approved` in the stored state means "the licence was accepted", while this says "the user
//! allows this model, with this weights hash, to run for this module". It is a human decision
//! (R5.12); the engine writes it only from the `human_only` commands. Registering, importing or
//! accepting a licence never creates one, and nothing here starts a model. The time comes from the
//! caller (Unix seconds).

use serde::{Deserialize, Serialize};

use crate::acceptance::weight_hash;
use crate::error::ModelError;
use crate::hash::Sha256Hex;
use crate::record::ModelRecord;

const MODULE_MAX: usize = 64;

/// One approval: a model id, the weights hash it was given for, and the module.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RunApproval {
    pub model: String,
    pub weight_sha256: String,
    /// The module (a capability or module id such as `transcript.generate`).
    pub module: String,
    pub approved_at: u64,
}

/// All run approvals, kept sorted and unique per (model, hash, module).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunApprovals {
    entries: Vec<RunApproval>,
}

/// A module id: 1 to 64 of `a-z`, `0-9`, `.`, `_`, `-`.
pub fn check_module(module: &str) -> Result<(), ModelError> {
    let ok = !module.is_empty()
        && module.len() <= MODULE_MAX
        && module.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'));
    if ok { Ok(()) } else { Err(ModelError::Invalid { field: "module", reason: "1 to 64 of a-z, 0-9, '.', '_', '-'" }) }
}

impl RunApprovals {
    pub fn new() -> Self {
        Self::default()
    }

    fn position(&self, model: &str, hash: &str, module: &str) -> Result<usize, usize> {
        self.entries.binary_search_by(|e| (e.model.as_str(), e.weight_sha256.as_str(), e.module.as_str()).cmp(&(model, hash, module)))
    }

    /// Records the approval. `Ok(false)` if it was already on record (the first one is kept) or the
    /// record has no file; an invalid module id is an error.
    pub fn approve(&mut self, rec: &ModelRecord, module: &str, approved_at: u64) -> Result<bool, ModelError> {
        check_module(module)?;
        let Some(h) = weight_hash(rec) else { return Ok(false) };
        match self.position(rec.id.as_str(), h.as_str(), module) {
            Ok(_) => Ok(false),
            Err(i) => {
                self.entries
                    .insert(i, RunApproval { model: rec.id.as_str().to_owned(), weight_sha256: h.as_str().to_owned(), module: module.to_owned(), approved_at });
                Ok(true)
            }
        }
    }

    /// The modules approved for the model id, whatever the weights.
    pub fn modules_of(&self, model: &str) -> Vec<String> {
        let mut out: Vec<String> = self.entries.iter().filter(|e| e.model == model).map(|e| e.module.clone()).collect();
        out.sort();
        out.dedup();
        out
    }

    /// Takes back every approval of the model id (the model is deleted).
    pub fn forget_model(&mut self, model: &str) {
        self.entries.retain(|e| e.model != model);
    }

    /// Takes the approval back. `false` if there was none.
    pub fn revoke(&mut self, rec: &ModelRecord, module: &str) -> bool {
        let Some(h) = weight_hash(rec) else { return false };
        match self.position(rec.id.as_str(), h.as_str(), module) {
            Ok(i) => {
                self.entries.remove(i);
                true
            }
            Err(_) => false,
        }
    }

    /// Whether this model, with these weights, may run for the module. Another hash is not approved.
    pub fn is_approved(&self, rec: &ModelRecord, module: &str) -> bool {
        weight_hash(rec).is_some_and(|h| self.position(rec.id.as_str(), h.as_str(), module).is_ok())
    }

    /// The approvals of this model and weights hash.
    pub fn for_model<'a>(&'a self, rec: &'a ModelRecord) -> impl Iterator<Item = &'a RunApproval> {
        let owned = weight_hash(rec);
        self.entries.iter().filter(move |e| e.model == rec.id.as_str() && Some(e.weight_sha256.as_str()) == owned.as_ref().map(Sha256Hex::as_str))
    }

    pub fn iter(&self) -> impl Iterator<Item = &RunApproval> {
        self.entries.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::Sha256Hex;
    use crate::record::tests::sample;

    #[test]
    fn approval_is_per_model_hash_and_module() {
        let r = sample("a/b");
        let mut a = RunApprovals::new();
        assert!(!a.is_approved(&r, "transcript.generate"));
        assert_eq!(a.approve(&r, "transcript.generate", 5), Ok(true));
        assert_eq!(a.approve(&r, "transcript.generate", 9), Ok(false), "the first one is kept");
        assert!(a.is_approved(&r, "transcript.generate") && !a.is_approved(&r, "audio.detectSpeech".to_lowercase().as_str()));
        let mut other = r.clone();
        other.artifacts[0].sha256 = Sha256Hex::parse(&"b".repeat(64)).unwrap();
        assert!(!a.is_approved(&other, "transcript.generate"), "another hash needs a new approval");
        assert_eq!(a.for_model(&r).count(), 1);
        assert!(a.revoke(&r, "transcript.generate") && !a.revoke(&r, "transcript.generate"));
    }

    #[test]
    fn bad_module_ids_and_records_without_a_file_record_nothing() {
        let r = sample("a/b");
        let mut a = RunApprovals::new();
        for m in ["", "A", "a b", "a/b", &"x".repeat(65)] {
            assert!(a.approve(&r, m, 1).is_err(), "{m}");
        }
        let mut empty = r.clone();
        empty.artifacts.clear();
        assert_eq!(a.approve(&empty, "m", 1), Ok(false));
        assert!(!a.is_approved(&empty, "m") && a.iter().count() == 0);
    }

    #[test]
    fn serde_round_trip_keeps_the_order() {
        let mut a = RunApprovals::new();
        a.approve(&sample("b/b"), "z", 1).unwrap();
        a.approve(&sample("a/a"), "y", 2).unwrap();
        let back: RunApprovals = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(a, back);
        assert_eq!(back.iter().next().map(|e| e.model.as_str()), Some("a/a"));
    }
}
