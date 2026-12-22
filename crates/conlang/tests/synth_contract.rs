//! Offline contract: conlang word/sentence → IPA → Tick plan → runtime request → mock output.

use cfa4_ai_runtime_api::{InferenceRequest, InferenceTask, PathAllowlist, RequestLimits};
use cfa4_conlang::{Language, ProsodyParams, Settings, Style, SynthError, SynthTask, mock_synthesize, plan_ipa, synthesis_request};
use cfa4_time::Tick;

fn runtime_request(json: serde_json::Value) -> InferenceRequest {
    serde_json::from_value(json).expect("runtime JSON")
}

#[test]
fn spelling_to_ipa_to_ticks_to_tts_request_is_deterministic() {
    let lang = Language::generate("Bridge", 2026, &Settings::preset(Style::Melodic)).unwrap();
    let fire = lang.word("fire").expect("basic gloss").word.spelling();
    let water = lang.word("water").expect("basic gloss").word.spelling();
    let sentence = format!("{fire} {water}");
    let plan = lang.plan_spelling(&sentence, ProsodyParams::default()).unwrap();
    assert!(!plan.phonemes.is_empty());
    assert_eq!(plan.words.len(), 2);
    assert!(plan.sentence_end > plan.sentence_start);
    for p in &plan.phonemes {
        assert!(p.duration > Tick::ZERO);
        assert!(p.start >= plan.sentence_start);
        assert!(Tick(p.start.0 + p.duration.0) <= plan.sentence_end);
    }
    for s in &plan.syllables {
        assert!(s.duration > Tick::ZERO);
    }

    let req = lang.synthesis_request(plan, SynthTask::AudioTts, "job-conlang-1", "user-tts-model", "local-1", "trace-conlang-1", None).unwrap();
    let json = req.to_runtime_json();
    let inference = runtime_request(json);
    assert_eq!(inference.task, InferenceTask::AudioTts);
    inference.validate(&RequestLimits::default(), &PathAllowlist::default()).unwrap();

    let a = mock_synthesize(&req).unwrap();
    let b = mock_synthesize(&req).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.source_sha256, req.source_sha256);
    assert_eq!(a.provenance.digest_sha256, req.provenance.digest_sha256);
    assert_eq!(a.sample_rate, 48_000);
    assert_eq!(a.channels, 1);
    assert!(a.duration > Tick::ZERO);
}

#[test]
fn ipa_voice_design_request_validates() {
    let plan = plan_ipa("/ˈama ta/", "art-x-bridge", ProsodyParams { tempo_milli: 1_200, pitch_millihz: 140_000 }).unwrap();
    let req = synthesis_request(plan, SynthTask::VoiceDesign, "job-vd-1", "user-vd-model", "local-1", "trace-vd-1", Some("low warm narrator".into())).unwrap();
    let inference = runtime_request(req.to_runtime_json());
    assert_eq!(inference.task, InferenceTask::VoiceDesign);
    inference.validate(&RequestLimits::default(), &PathAllowlist::default()).unwrap();
    let out = mock_synthesize(&req).unwrap();
    assert_eq!(out.provenance.language_id, "art-x-bridge");
    assert_eq!(out.provenance.model_id, "user-vd-model");
    assert!(!out.provenance.phoneme_inventory_sha256.is_empty());
}

#[test]
fn empty_and_invalid_ipa_are_clean_errors() {
    assert_eq!(plan_ipa("", "art-x-bridge", ProsodyParams::default()).unwrap_err(), SynthError::Empty);
    assert!(matches!(plan_ipa("not-ipa-$$$", "art-x-bridge", ProsodyParams::default()), Err(SynthError::InvalidIpa { .. })));
    let lang = Language::generate("Bridge", 1, &Settings::preset(Style::Harsh)).unwrap();
    assert_eq!(lang.plan_spelling("   ", ProsodyParams::default()).unwrap_err(), SynthError::Empty);
    assert_eq!(lang.plan_spelling("@@@", ProsodyParams::default()).unwrap_err(), SynthError::InvalidSpelling);
}

#[test]
fn tampered_source_hash_is_rejected() {
    let plan = plan_ipa("ama", "art-x-bridge", ProsodyParams::default()).unwrap();
    let mut req = synthesis_request(plan, SynthTask::AudioTts, "job-2", "m", "1", "t", None).unwrap();
    req.source_sha256.replace_range(..1, "0");
    if req.source_sha256 == req.provenance.source_sha256 {
        req.source_sha256 = "0".repeat(64);
    }
    assert_eq!(mock_synthesize(&req).unwrap_err(), SynthError::SourceMismatch);
}
