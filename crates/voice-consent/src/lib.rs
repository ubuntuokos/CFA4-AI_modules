//! CFA4 AUDIO-LAYER M6: `human_only` voice-clone consent ledger and RFC 8785 JCS audit chain.
//!
//! Layer L2. No database, no SQL migration, no network, no `unsafe`. Persistence is in-memory
//! plus optional JSONL. PostgreSQL `ai.voice_consent` waits for `#334` (ADR 0025).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod chain;
pub mod error;
pub mod gate;
pub mod jsonl;
pub mod origin;
pub mod record;

pub use chain::{AuditEntry, ConsentAuditChain, GENESIS_PREV_HASH, hash_link, jcs_payload};
pub use error::{ConsentError, Result};
pub use gate::{ConsentWrite, GrantConsentRequest, VoiceConsentGate};
pub use jsonl::{JsonlSnapshot, export_jsonl, import_jsonl};
pub use origin::ExecutionOrigin;
pub use record::{VoiceConsentRecord, VoiceConsentScope};

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use serde_json::json;

    use super::*;
    use crate::chain::ConsentAuditChain;

    const EVIDENCE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn t(secs: i64) -> chrono::DateTime<Utc> {
        Utc.timestamp_opt(secs, 0).single().unwrap()
    }

    fn grant_req(id: &str, speaker: &str, scope: VoiceConsentScope) -> GrantConsentRequest {
        GrantConsentRequest {
            consent_id: id.into(),
            speaker_id: speaker.into(),
            speaker_display_name: "Speaker".into(),
            scope,
            evidence_sha256: EVIDENCE.into(),
            granted_at: t(1_700_000_000),
            expires_at: Some(t(1_800_000_000)),
        }
    }

    #[test]
    fn human_only_grant_and_revoke() {
        let gate = VoiceConsentGate::new();
        assert!(gate.grant_consent(ExecutionOrigin::HumanGui, grant_req("c1", "spk", VoiceConsentScope::VoiceClone)).is_ok());
        for origin in [ExecutionOrigin::Mcp, ExecutionOrigin::Cli, ExecutionOrigin::Api, ExecutionOrigin::Agent, ExecutionOrigin::Automation] {
            assert_eq!(gate.grant_consent(origin, grant_req("c2", "spk", VoiceConsentScope::VoiceClone)), Err(ConsentError::HumanOnlyRequired));
            assert_eq!(gate.revoke_consent(origin, "c1", t(1_700_000_100)), Err(ConsentError::HumanOnlyRequired));
        }
        assert!(gate.revoke_consent(ExecutionOrigin::HumanGui, "c1", t(1_700_000_100)).is_ok());
    }

    #[test]
    fn expired_and_revoked_consent_are_refused() {
        let gate = VoiceConsentGate::new();
        let mut req = grant_req("c-exp", "spk-exp", VoiceConsentScope::VoiceClone);
        req.expires_at = Some(t(1_700_000_050));
        gate.grant_consent(ExecutionOrigin::HumanGui, req).unwrap();
        assert!(matches!(gate.verify_active_consent("spk-exp", VoiceConsentScope::VoiceClone, t(1_700_000_050)), Err(ConsentError::Expired(_))));
        assert!(gate.verify_active_consent("spk-exp", VoiceConsentScope::VoiceClone, t(1_700_000_049)).is_ok());

        gate.grant_consent(ExecutionOrigin::HumanGui, grant_req("c-rev", "spk-rev", VoiceConsentScope::VoiceConversion)).unwrap();
        gate.revoke_consent(ExecutionOrigin::HumanGui, "c-rev", t(1_700_000_200)).unwrap();
        assert!(matches!(gate.verify_active_consent("spk-rev", VoiceConsentScope::VoiceConversion, t(1_700_000_300)), Err(ConsentError::Revoked(_))));
    }

    #[test]
    fn jcs_sorts_keys_and_hash_chain_detects_tampering() {
        let jcs = jcs_payload(1, "voice_consent.grant", &json!({"b": 1, "a": 2})).unwrap();
        assert_eq!(String::from_utf8(jcs.clone()).unwrap(), r#"{"action":"voice_consent.grant","payload":{"a":2,"b":1},"seq":1}"#);

        // UTF-16: U+1F600 (surrogates) sorts before U+FB33.
        let utf = cfa4_audit::canonical_bytes(&json!({"\u{fb33}": 1, "\u{1f600}": 2})).unwrap();
        assert_eq!(String::from_utf8(utf).unwrap(), "{\"\u{1f600}\":2,\"\u{fb33}\":1}");

        let mut chain = ConsentAuditChain::new();
        chain.append("voice_consent.grant", json!({"consent_id": "c1", "n": 1})).unwrap();
        chain.append("voice_consent.grant", json!({"consent_id": "c2", "n": 2})).unwrap();
        chain.append("voice_consent.revoke", json!({"consent_id": "c1"})).unwrap();
        chain.verify_chain().unwrap();

        let mut mutated = chain.clone();
        mutated.entries_mut_for_test()[1].payload = json!({"consent_id": "c2", "n": 99});
        assert!(matches!(mutated.verify_chain(), Err(ConsentError::ChainBroken(_))));

        let mut deleted = chain.clone();
        deleted.entries_mut_for_test().remove(1);
        assert!(deleted.verify_chain().is_err());

        let mut swapped = chain.clone();
        swapped.entries_mut_for_test().swap(0, 1);
        assert!(swapped.verify_chain().is_err());

        let mut flipped = chain.clone();
        let hash = flipped.entries_mut_for_test()[0].entry_hash.clone();
        let mut bytes = hash.into_bytes();
        bytes[0] = if bytes[0] == b'0' { b'1' } else { b'0' };
        flipped.entries_mut_for_test()[0].entry_hash = String::from_utf8(bytes).unwrap();
        assert!(matches!(flipped.verify_chain(), Err(ConsentError::ChainBroken(1))));
    }

    #[test]
    fn jsonl_round_trip_revalidates_the_chain() {
        let gate = VoiceConsentGate::new();
        gate.grant_consent(ExecutionOrigin::HumanGui, grant_req("c1", "spk", VoiceConsentScope::VoiceClone)).unwrap();
        gate.revoke_consent(ExecutionOrigin::HumanGui, "c1", t(1_700_000_100)).unwrap();
        let dir = std::env::temp_dir().join(format!("cfa4-voice-consent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ledger.jsonl");
        gate.export_jsonl(&path).unwrap();

        let loaded = VoiceConsentGate::new();
        loaded.import_jsonl(&path).unwrap();
        loaded.verify_chain().unwrap();
        assert!(matches!(loaded.verify_active_consent("spk", VoiceConsentScope::VoiceClone, t(1_700_000_200)), Err(ConsentError::Revoked(_))));

        let mut raw = std::fs::read_to_string(&path).unwrap();
        raw = raw.replacen("voice_consent.grant", "voice_consent.GRANT", 1);
        std::fs::write(&path, raw).unwrap();
        let broken = VoiceConsentGate::new();
        assert!(broken.import_jsonl(&path).is_err());
    }
}
