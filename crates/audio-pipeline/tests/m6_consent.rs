//! M6 clone gate: human_only consent, expiry/revoke, provenance consent_id + audit_hash, U1 licence.

use cfa4_ai_jobs::AudioJobProvenance;
use cfa4_ai_models::P1_F5_TTS_ID;
use cfa4_audio_pipeline::{PipelineError, admit_clone_or_conversion, attach_consent_provenance};
use cfa4_voice_consent::{ExecutionOrigin, GrantConsentRequest, VoiceConsentGate, VoiceConsentScope};
use chrono::{TimeZone, Utc};
use serde_json::json;

const EVIDENCE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const H1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const H2: &str = "2222222222222222222222222222222222222222222222222222222222222222";

fn t(secs: i64) -> chrono::DateTime<Utc> {
    Utc.timestamp_opt(secs, 0).single().unwrap()
}

fn grant(gate: &VoiceConsentGate, id: &str, speaker: &str, scope: VoiceConsentScope, expires: Option<i64>) {
    gate.grant_consent(
        ExecutionOrigin::HumanGui,
        GrantConsentRequest {
            consent_id: id.into(),
            speaker_id: speaker.into(),
            speaker_display_name: "Speaker".into(),
            scope,
            evidence_sha256: EVIDENCE.into(),
            granted_at: t(1_700_000_000),
            expires_at: expires.map(t),
        },
    )
    .unwrap();
}

fn base_prov() -> AudioJobProvenance {
    AudioJobProvenance {
        job_id: "job-clone-1".into(),
        source_sha256: H1.into(),
        output_sha256: H2.into(),
        model_id: P1_F5_TTS_ID.into(),
        model_version: "user-supplied".into(),
        runtime_version: "audio-worker".into(),
        backend: "mock".into(),
        params_json: json!({"capability": "voice_clone"}),
        sample_rate: 48_000,
        channels: 1,
        created_at_unix: 1_700_000_000,
        consent_id: None,
        audit_hash: None,
    }
}

#[test]
fn clone_requires_active_consent_and_writes_provenance() {
    let gate = VoiceConsentGate::new();
    let now = t(1_700_000_100);
    assert!(matches!(admit_clone_or_conversion(&gate, "spk", VoiceConsentScope::VoiceClone, now, P1_F5_TTS_ID, true), Err(PipelineError::Consent(_))));

    grant(&gate, "c1", "spk", VoiceConsentScope::VoiceClone, Some(1_800_000_000));
    assert!(matches!(admit_clone_or_conversion(&gate, "spk", VoiceConsentScope::VoiceClone, now, P1_F5_TTS_ID, false), Err(PipelineError::License(_))));
    let proof = admit_clone_or_conversion(&gate, "spk", VoiceConsentScope::VoiceClone, now, P1_F5_TTS_ID, true).unwrap();
    assert_eq!(proof.consent_id, "c1");
    assert_eq!(proof.audit_hash.len(), 64);

    let mut prov = base_prov();
    attach_consent_provenance(&mut prov, &proof).unwrap();
    assert_eq!(prov.consent_id.as_deref(), Some("c1"));
    assert_eq!(prov.audit_hash.as_deref(), Some(proof.audit_hash.as_str()));
}

#[test]
fn expired_and_revoked_clone_are_refused() {
    let gate = VoiceConsentGate::new();
    grant(&gate, "c-exp", "spk-exp", VoiceConsentScope::VoiceClone, Some(1_700_000_050));
    assert!(matches!(
        admit_clone_or_conversion(&gate, "spk-exp", VoiceConsentScope::VoiceClone, t(1_700_000_050), P1_F5_TTS_ID, true),
        Err(PipelineError::Consent(_))
    ));

    grant(&gate, "c-rev", "spk-rev", VoiceConsentScope::VoiceConversion, None);
    gate.revoke_consent(ExecutionOrigin::HumanGui, "c-rev", t(1_700_000_200)).unwrap();
    assert!(matches!(
        admit_clone_or_conversion(&gate, "spk-rev", VoiceConsentScope::VoiceConversion, t(1_700_000_300), P1_F5_TTS_ID, true),
        Err(PipelineError::Consent(_))
    ));
}

#[test]
fn mcp_cannot_grant_consent_for_the_pipeline() {
    let gate = VoiceConsentGate::new();
    let err = gate
        .grant_consent(
            ExecutionOrigin::Mcp,
            GrantConsentRequest {
                consent_id: "c-mcp".into(),
                speaker_id: "spk".into(),
                speaker_display_name: "Speaker".into(),
                scope: VoiceConsentScope::VoiceClone,
                evidence_sha256: EVIDENCE.into(),
                granted_at: t(1_700_000_000),
                expires_at: None,
            },
        )
        .unwrap_err();
    assert_eq!(err, cfa4_voice_consent::ConsentError::HumanOnlyRequired);
    assert!(admit_clone_or_conversion(&gate, "spk", VoiceConsentScope::VoiceClone, t(1_700_000_100), P1_F5_TTS_ID, true).is_err());
}
