//! Suggestion for a missing or discontinued model (MM-F5, plan AC-26).
//!
//! Pure data: given a capability and, optionally, the model that was wanted, the result is a card
//! for the user (or nothing to do). Nothing is downloaded, installed or started, there is no
//! network and no automatic switch (owner decisions 2026-11-22: "the manager suggests, the user
//! decides"). For a discontinued or unknown model, substitutes are listed with the installed ones first.

use serde::{Deserialize, Serialize};

use crate::acceptance::Acceptances;
use crate::catalog::Catalog;
use crate::license::LicensePart;
use crate::record::{ModelId, ModelRecord};
use crate::state::SourceStatus;

/// What the user is shown for one candidate model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: ModelId,
    pub family: String,
    pub size_bytes: u64,
    pub source_url: String,
    pub source_status: SourceStatus,
    /// Already on disk and usable.
    pub installed: bool,
    pub vram_mib: Option<u64>,
    /// The user must accept the terms before the download (unclear weights or dataset licence).
    pub needs_acceptance: bool,
    pub warnings: Vec<LicensePart>,
}

/// The answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Suggestion {
    /// A usable model exists; nothing to show.
    Ready(ModelId),
    /// The wanted model is not installed: one card, nothing started.
    Offer(Card),
    /// The wanted model is gone or unknown: other models for the capability, installed first.
    Substitutes { wanted: Option<ModelId>, candidates: Vec<Card> },
    /// No model in the catalogue serves the capability.
    NoCandidate,
}

fn card(rec: &ModelRecord, acc: &Acceptances, project: Option<&str>) -> Card {
    Card {
        id: rec.id.clone(),
        family: rec.family.clone(),
        size_bytes: rec.total_size(),
        source_url: rec.source.url.clone(),
        source_status: rec.source.status,
        installed: rec.state.usable(),
        vram_mib: rec.vram_mib,
        needs_acceptance: acc.needs_acceptance(rec, project),
        warnings: rec.license.warnings(),
    }
}

/// Suggests what to do for `capability`. `wanted` is the model a module asked for, if any.
pub fn suggest(catalog: &Catalog, capability: &str, wanted: Option<&ModelId>, acc: &Acceptances, project: Option<&str>) -> Suggestion {
    let serving = |r: &&ModelRecord| r.capabilities.iter().any(|c| c == capability);
    let all: Vec<&ModelRecord> = catalog.search(&Default::default()).into_iter().filter(serving).collect();
    if let Some(w) = wanted
        && let Some(rec) = catalog.get(w)
    {
        if rec.state.usable() {
            return Suggestion::Ready(rec.id.clone());
        }
        if !rec.source.status.gone() && !rec.source.trust.refused() {
            return Suggestion::Offer(card(rec, acc, project));
        }
    } else if wanted.is_none()
        && let Some(r) = all.iter().find(|r| r.state.usable())
    {
        return Suggestion::Ready(r.id.clone());
    }
    let mut cands: Vec<&ModelRecord> =
        all.into_iter().filter(|r| Some(&r.id) != wanted && !r.source.trust.refused() && (r.state.usable() || !r.source.status.gone())).collect();
    cands.sort_by_key(|r| (!r.state.usable(), r.id.as_str().to_owned()));
    if cands.is_empty() {
        return Suggestion::NoCandidate;
    }
    Suggestion::Substitutes { wanted: wanted.cloned(), candidates: cands.into_iter().map(|r| card(r, acc, project)).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::tests::sample;
    use crate::state::{ModelState, SourceTrust};

    fn rec(id: &str, state: ModelState, status: SourceStatus) -> ModelRecord {
        let mut r = sample(id);
        r.state = state;
        r.source.status = status;
        r
    }

    fn cat(v: Vec<ModelRecord>) -> Catalog {
        let mut c = Catalog::new();
        for r in v {
            c.insert(r).unwrap();
        }
        c
    }

    fn id(s: &str) -> ModelId {
        ModelId::new(s).unwrap()
    }

    #[test]
    fn installed_model_is_ready_and_nothing_is_shown() {
        let c = cat(vec![rec("a/one", ModelState::Installed, SourceStatus::Ok)]);
        assert_eq!(suggest(&c, "audio.vad", Some(&id("a/one")), &Acceptances::new(), None), Suggestion::Ready(id("a/one")));
        assert_eq!(suggest(&c, "audio.vad", None, &Acceptances::new(), None), Suggestion::Ready(id("a/one")));
    }

    #[test]
    fn missing_model_is_one_card_without_starting_anything() {
        let c = cat(vec![rec("a/one", ModelState::Installable, SourceStatus::Ok)]);
        let Suggestion::Offer(card) = suggest(&c, "audio.vad", Some(&id("a/one")), &Acceptances::new(), None) else { panic!("no offer") };
        assert!(!card.installed && card.size_bytes == 10);
    }

    #[test]
    fn discontinued_model_gets_substitutes_installed_first() {
        let c = cat(vec![
            rec("a/gone", ModelState::Installable, SourceStatus::Discontinued),
            rec("b/new", ModelState::Installable, SourceStatus::Ok),
            rec("c/have", ModelState::Installed, SourceStatus::Ok),
        ]);
        let Suggestion::Substitutes { candidates, .. } = suggest(&c, "audio.vad", Some(&id("a/gone")), &Acceptances::new(), None) else {
            panic!("no substitutes")
        };
        let ids: Vec<_> = candidates.iter().map(|k| k.id.as_str().to_owned()).collect();
        assert_eq!(ids, ["c/have", "b/new"]);
    }

    #[test]
    fn unknown_wanted_model_and_blocked_sources() {
        let mut blocked = rec("x/bad", ModelState::Installable, SourceStatus::Ok);
        blocked.source.trust = SourceTrust::Blocked;
        let c = cat(vec![blocked]);
        assert_eq!(suggest(&c, "audio.vad", Some(&id("nope/x")), &Acceptances::new(), None), Suggestion::NoCandidate);
        assert_eq!(suggest(&c, "other.cap", None, &Acceptances::new(), None), Suggestion::NoCandidate);
    }

    #[test]
    fn card_says_when_acceptance_is_needed() {
        let mut r = rec("a/one", ModelState::Installable, SourceStatus::Ok);
        r.license.weights = crate::license::LicenseText::new("unknown").unwrap();
        let c = cat(vec![r.clone()]);
        let mut acc = Acceptances::new();
        let Suggestion::Offer(k) = suggest(&c, "audio.vad", Some(&id("a/one")), &acc, None) else { panic!() };
        assert!(k.needs_acceptance && !k.warnings.is_empty());
        acc.accept(&r, crate::acceptance::Scope::Everywhere, 1, "");
        let Suggestion::Offer(k) = suggest(&c, "audio.vad", Some(&id("a/one")), &acc, None) else { panic!() };
        assert!(!k.needs_acceptance);
    }
}
