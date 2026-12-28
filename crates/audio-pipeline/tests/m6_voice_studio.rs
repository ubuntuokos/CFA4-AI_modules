//! M6 round 2: Voice Studio takes, Voice Design, Captures, conlang, diarization, MCP gate, JCS chain.

use cfa4_audio_pipeline::{
    AudioDenoiseRequest, AudioMcpAuditChain, AudioSeparationRequest, AudioStemKind, DIARIZATION_SCHEMA, McpGateError, PipelineError, TakeOrigin, VoiceCapture,
    VoiceDesignSpec, VoiceStudioSession, evaluate_mcp_call, mock_denoise, mock_diarize, mock_separate, mock_take, refuse_capture_download, refuse_network,
    run_mcp_tool, schedule_conlang_utterance,
};
use cfa4_conlang::{ProsodyParams, SynthTask, plan_ipa, synthesis_request};
use cfa4_time::Tick;
use cfa4_voice_consent::{ExecutionOrigin, GrantConsentRequest, VoiceConsentGate, VoiceConsentScope};
use chrono::{TimeZone, Utc};
use serde_json::json;

const H1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const EVIDENCE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn t(secs: i64) -> chrono::DateTime<Utc> {
    Utc.timestamp_opt(secs, 0).single().unwrap()
}

fn grant(gate: &VoiceConsentGate, id: &str, speaker: &str, scope: VoiceConsentScope) {
    gate.grant_consent(
        ExecutionOrigin::HumanGui,
        GrantConsentRequest {
            consent_id: id.into(),
            speaker_id: speaker.into(),
            speaker_display_name: "Speaker".into(),
            scope,
            evidence_sha256: EVIDENCE.into(),
            granted_at: t(1_700_000_000),
            expires_at: Some(t(1_800_000_000)),
        },
    )
    .unwrap();
}

#[test]
fn original_take_is_never_overwritten_and_active_switch_keeps_history() {
    let mut session = VoiceStudioSession::new("sess-1").unwrap();
    session.add_track("nar", "Narration").unwrap();
    let first = mock_take("take-a", Tick::ZERO, Tick(48_000), TakeOrigin::Recorded, "job-a", H1, t(1_700_000_000)).unwrap();
    session.add_take("nar", first.clone()).unwrap();
    let original_hash = session.track("nar").unwrap().take("take-a").unwrap().output_sha256.clone();

    let second = mock_take("take-b", Tick::ZERO, Tick(48_000), TakeOrigin::Tts, "job-b", H1, t(1_700_000_100)).unwrap();
    session.add_take("nar", second).unwrap();
    session.set_active_take("nar", "take-b").unwrap();

    let track = session.track("nar").unwrap();
    assert_eq!(track.takes().len(), 2);
    assert_eq!(track.take("take-a").unwrap().output_sha256, original_hash);
    assert_eq!(track.take("take-a").unwrap().take_version, 1);
    assert_eq!(track.take("take-b").unwrap().take_version, 2);
    assert_eq!(track.active_take.as_deref(), Some("take-b"));
    assert!(track.history().len() >= 3);

    let overwrite = mock_take("take-a", Tick::ZERO, Tick(24_000), TakeOrigin::Tts, "job-c", H1, t(1_700_000_200)).unwrap();
    let err = session.add_take("nar", overwrite).unwrap_err();
    assert!(matches!(err, PipelineError::VoiceStudio(_)));
    assert_eq!(session.track("nar").unwrap().take("take-a").unwrap().output_sha256, original_hash);
}

#[test]
fn voice_design_validates_the_35_language_matrix_without_cloning() {
    let spec = VoiceDesignSpec {
        id: "vd-1".into(),
        label: "Warm narrator".into(),
        language_code: "hu".into(),
        timbre_description: "low warm synthetic narrator".into(),
        speaking_rate: 1_000,
        pitch_semitones: -2,
        energy_db: 0,
    };
    spec.validate().unwrap();
    assert!(spec.is_synthetic());

    let mut bad = spec.clone();
    bad.language_code = "xx-unknown".into();
    assert!(matches!(bad.validate(), Err(PipelineError::LanguageUnsupported(_))));

    let mut session = VoiceStudioSession::new("sess-vd").unwrap();
    session.add_design(spec).unwrap();
    assert_eq!(session.designs().len(), 1);
}

#[test]
fn captures_store_metadata_only_and_refuse_download() {
    let capture = VoiceCapture {
        capture_id: "cap-1".into(),
        label: "Interview A".into(),
        sha256: H1.into(),
        duration_tick: Tick(96_000),
        sample_rate_hz: 48_000,
        language_code: "en".into(),
        snr_db_estimate: 28,
        qc_passed: true,
    };
    capture.validate().unwrap();
    let mut session = VoiceStudioSession::new("sess-cap").unwrap();
    session.add_capture(capture).unwrap();
    assert_eq!(session.captures().len(), 1);
    assert!(matches!(refuse_capture_download(), Err(PipelineError::AutoDownloadRefused)));
}

#[test]
fn conlang_utterance_becomes_a_timeline_take_with_provenance() {
    let plan = plan_ipa("ˈkasa taː", "art-x-test", ProsodyParams::default()).unwrap();
    let req = synthesis_request(plan.clone(), SynthTask::AudioTts, "job-cl-1", "user-tts-model", "local-1", "trace-cl-1", None).unwrap();
    let mut session = VoiceStudioSession::new("sess-cl").unwrap();
    session.add_track("conlang", "Conlang").unwrap();
    let take = schedule_conlang_utterance(&mut session, "conlang", "take-cl-1", Tick(1_000), &plan, &req, t(1_700_000_000)).unwrap();
    assert_eq!(take.origin, TakeOrigin::Conlang);
    assert_eq!(take.start_tick, Tick(1_000));
    assert!(take.duration_tick.0 > 0);
    assert_eq!(take.provenance.job_id, "job-cl-1");
    assert_eq!(take.provenance.source_sha256, req.source_sha256);
    assert_eq!(take.take_version, 1);
    take.provenance.validate().unwrap();
}

#[test]
fn diarization_payload_uses_the_mi_schema_and_ticks() {
    let payload = mock_diarize(H1, Tick(96_000), "prov-diar-1").unwrap();
    payload.validate().unwrap();
    assert_eq!(payload.schema_version, DIARIZATION_SCHEMA);
    assert_eq!(payload.schema_version, "cfa4.mi.audio.diarization.v1");
    assert_eq!(payload.segments.len(), 2);
    assert!(payload.segments[0].end_tick.0 > payload.segments[0].start_tick.0);
    let json = serde_json::to_value(&payload).unwrap();
    assert_eq!(json["schema_version"], "cfa4.mi.audio.diarization.v1");
    assert!(json["segments"][0]["start_tick"].is_i64());
}

#[test]
fn separation_and_denoise_emit_hashes_and_provenance_offline() {
    let created = t(1_700_000_000);
    let sep = mock_separate(
        &AudioSeparationRequest {
            job_id: "job-sep-1".into(),
            source_sha256: H1.into(),
            stems: vec![AudioStemKind::Vocals, AudioStemKind::Music, AudioStemKind::Dialogue, AudioStemKind::Effects, AudioStemKind::Ambience],
            model_id: "user-sep-model".into(),
            model_version: "local".into(),
        },
        created,
    )
    .unwrap();
    assert_eq!(sep.stems.len(), 5);
    assert!(sep.worker_isolated);
    assert!(!sep.network_used);
    sep.provenance.validate().unwrap();
    assert_eq!(sep.provenance.source_sha256, H1);
    for stem in &sep.stems {
        assert_eq!(stem.sha256.len(), 64);
        assert_ne!(stem.sha256, H1);
    }

    let den = mock_denoise(
        &AudioDenoiseRequest {
            job_id: "job-dn-1".into(),
            source_sha256: H1.into(),
            denoise_level: 40,
            dereverb_level: 20,
            dialogue_enhance_level: 55,
            model_id: "user-dn-model".into(),
            model_version: "local".into(),
        },
        created,
    )
    .unwrap();
    den.provenance.validate().unwrap();
    assert_eq!(den.output_sha256.len(), 64);
    assert!(den.worker_isolated);
    assert!(!den.network_used);
    assert!(matches!(refuse_network(), Err(PipelineError::AutoDownloadRefused)));
}

#[test]
fn mcp_human_only_tools_are_refused_for_every_non_gui_origin() {
    let ledger = VoiceConsentGate::new();
    let tools = ["audio.voice_consent.grant", "audio.voice_consent.revoke", "audio.model.download", "audio.model.install", "audio.license.accept"];
    let origins = [ExecutionOrigin::Mcp, ExecutionOrigin::Cli, ExecutionOrigin::Api, ExecutionOrigin::Agent, ExecutionOrigin::Automation];
    for origin in origins {
        for tool in tools {
            let mut chain = AudioMcpAuditChain::new();
            let err = evaluate_mcp_call(origin, tool, &json!({}), &ledger, &mut chain).unwrap_err();
            assert_eq!(err, McpGateError::HumanOnlyRequired, "{origin:?} {tool}");
            assert_eq!(chain.entries().len(), 1);
            chain.verify_chain().unwrap();
        }
    }
}

#[test]
fn clone_execute_requires_active_consent_and_fails_after_revoke() {
    let ledger = VoiceConsentGate::new();
    let mut chain = AudioMcpAuditChain::new();
    let payload = json!({"speaker_id": "spk", "now_unix": 1_700_000_100});
    let err = evaluate_mcp_call(ExecutionOrigin::Mcp, "audio.voice_clone.execute", &payload, &ledger, &mut chain).unwrap_err();
    assert_eq!(err, McpGateError::ConsentRequired);

    grant(&ledger, "c1", "spk", VoiceConsentScope::VoiceClone);
    let ok = evaluate_mcp_call(ExecutionOrigin::Mcp, "audio.voice_clone.execute", &payload, &ledger, &mut chain).unwrap();
    assert!(ok.allowed);
    assert_eq!(ok.consent_id.as_deref(), Some("c1"));
    run_mcp_tool(&ok, &payload).unwrap();

    ledger.revoke_consent(ExecutionOrigin::HumanGui, "c1", t(1_700_000_200)).unwrap();
    let after = json!({"speaker_id": "spk", "now_unix": 1_700_000_300});
    let err = evaluate_mcp_call(ExecutionOrigin::Agent, "audio.voice_clone.execute", &after, &ledger, &mut chain).unwrap_err();
    assert_eq!(err, McpGateError::ConsentRequired);

    grant(&ledger, "c2", "spk2", VoiceConsentScope::VoiceConversion);
    let conv = json!({"speaker_id": "spk2", "now_unix": 1_700_000_100});
    evaluate_mcp_call(ExecutionOrigin::Cli, "audio.voice_conversion.execute", &conv, &ledger, &mut chain).unwrap();
    chain.verify_chain().unwrap();
}

#[test]
fn allowed_mcp_tools_are_audited_on_the_jcs_chain() {
    let ledger = VoiceConsentGate::new();
    let mut chain = AudioMcpAuditChain::new();
    for tool in [
        "audio.asr.transcribe",
        "audio.vad.detect",
        "audio.tts.synthesize",
        "audio.align.force",
        "audio.diarize",
        "audio.separate",
        "audio.denoise",
        "audio.conlang.synthesize",
        "voice.render",
    ] {
        let out = evaluate_mcp_call(ExecutionOrigin::Mcp, tool, &json!({"job_id": "j1"}), &ledger, &mut chain).unwrap();
        assert!(out.allowed);
        assert_eq!(out.audit_hash.len(), 64);
    }
    chain.verify_chain().unwrap();
    assert_eq!(chain.entries().len(), 9);
}

#[test]
fn voice_studio_mcp_entry_uses_vs0_voice_render() {
    let catalog = cfa4_audio_pipeline::AudioMcpCatalog::new();
    let tool = catalog.get("voice.render").expect("VS-0 voice.render");
    assert!(!tool.human_only);
    assert!(!tool.requires_consent);
    assert!(catalog.get("audio.voice_studio.render").is_none());
    assert!(catalog.get("audio.tts.synthesize").is_some());
    assert!(catalog.get("audio.align.force").is_some());
    for missing in ["voice.voices", "voice.preview", "voice.alignToTranscript"] {
        assert!(catalog.get(missing).is_none(), "{missing} is not introduced in this catalog");
    }

    let ledger = VoiceConsentGate::new();
    let mut chain = AudioMcpAuditChain::new();
    let ok = evaluate_mcp_call(ExecutionOrigin::Mcp, "voice.render", &json!({"job_id": "j-vs0"}), &ledger, &mut chain).unwrap();
    assert!(ok.allowed);
    let err = evaluate_mcp_call(ExecutionOrigin::Mcp, "audio.voice_studio.render", &json!({"job_id": "j-old"}), &ledger, &mut chain).unwrap_err();
    assert!(matches!(err, McpGateError::UnknownTool(_)));
}
