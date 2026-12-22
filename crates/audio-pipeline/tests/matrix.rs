//! 35 CFA4 language codes: exact P0 support matrix (AC-29). Nothing is assumed verified.

use cfa4_audio_pipeline::{CFA4_LANGUAGE_CODES, SupportStatus, language_matrix, language_row};

#[test]
fn thirty_five_codes_are_listed_once() {
    assert_eq!(CFA4_LANGUAGE_CODES.len(), 35);
    let mut seen = std::collections::BTreeSet::new();
    for code in CFA4_LANGUAGE_CODES {
        assert!(seen.insert(code), "duplicate {code}");
    }
}

#[test]
fn matrix_never_marks_verified_without_measurement() {
    for row in language_matrix() {
        assert_ne!(row.whisper_asr, SupportStatus::Verified, "{}", row.code);
        assert_ne!(row.piper_tts, SupportStatus::Verified, "{}", row.code);
        assert_ne!(row.kokoro_tts, SupportStatus::Verified, "{}", row.code);
        assert_ne!(row.silero_vad, SupportStatus::Verified, "{}", row.code);
        assert!(matches!(row.whisper_asr, SupportStatus::Supported | SupportStatus::Unsupported), "{}", row.code);
    }
}

#[test]
fn hungarian_row_is_exact() {
    let hu = language_row("hu").unwrap();
    assert_eq!(hu.piper_tts, SupportStatus::Supported);
    assert_eq!(hu.kokoro_tts, SupportStatus::Unsupported);
    assert_eq!(hu.whisper_asr, SupportStatus::Supported);
    assert_eq!(hu.silero_vad, SupportStatus::Supported);
    assert_eq!(hu.asr_quality_host, "CFA4-AI-NYELVI-LEFEDETTSEG/NY-4");
}
