//! The 35 CFA4 language codes and the P0 engine support matrix (AC-19, AC-29).
//!
//! Status is never assumed: a code is `supported` only when the P0 catalogue lists it,
//! `unsupported` when it does not, and `verified` only after a measurement. F4 contract
//! tests do not mark any language `verified`. Hungarian ASR quality stays on NY-4.

use cfa4_ai_models::{P0_KOKORO_ID, P0_PIPER_HU_ID, P0_SILERO_ID, P0_WHISPER_ID, audio::p0_language_coverage};

/// Canonical host of Hungarian ASR WER/CER (AC-18, U4, D7). This crate does not duplicate that benchmark.
pub const NY4_ASR_HOST: &str = "CFA4-AI-NYELVI-LEFEDETTSEG/NY-4";

/// The 35 CFA4 language codes (`docs/ai/nyelvi-lefedettseg.toml`, `i18n`).
pub const CFA4_LANGUAGE_CODES: [&str; 35] = [
    "en", "en-gb", "en-au", "hu", "de", "es", "fr", "it", "pt-br", "id", "ja", "ko", "zh-cn", "zh-hant", "ru", "uk", "pl", "tr", "nl", "cs", "vi", "el", "sv",
    "sr-latn", "bg", "ka", "da", "fi", "lt", "hr", "kk", "sl", "et", "sr", "te",
];

/// Exact support of one language on one P0 engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportStatus {
    /// Measured quality gate passed. F4 does not emit this: no P0 engine is measured here.
    Verified,
    /// Listed on the P0 catalogue for this engine. Not a quality claim.
    Supported,
    /// Not listed. Never treated as supported.
    Unsupported,
}

impl SupportStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Supported => "supported",
            Self::Unsupported => "unsupported",
        }
    }
}

/// One row of the 35-code matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageRow {
    pub code: &'static str,
    pub whisper_asr: SupportStatus,
    pub piper_tts: SupportStatus,
    pub kokoro_tts: SupportStatus,
    pub silero_vad: SupportStatus,
    /// Hungarian ASR quality host; empty for other codes.
    pub asr_quality_host: &'static str,
}

fn listed(model_id: &str, code: &str) -> bool {
    p0_language_coverage().iter().any(|c| c.model_id == model_id && (c.languages.contains(&"*") || c.languages.contains(&code)))
}

fn status_for(model_id: &str, code: &str) -> SupportStatus {
    if listed(model_id, code) { SupportStatus::Supported } else { SupportStatus::Unsupported }
}

/// Deterministic 35-row matrix. `verified` is never filled by assumption.
pub fn language_matrix() -> [LanguageRow; 35] {
    let mut rows = [LanguageRow {
        code: "",
        whisper_asr: SupportStatus::Unsupported,
        piper_tts: SupportStatus::Unsupported,
        kokoro_tts: SupportStatus::Unsupported,
        silero_vad: SupportStatus::Unsupported,
        asr_quality_host: "",
    }; 35];
    for (i, code) in CFA4_LANGUAGE_CODES.iter().enumerate() {
        if let Some(slot) = rows.get_mut(i) {
            *slot = LanguageRow {
                code,
                whisper_asr: status_for(P0_WHISPER_ID, code),
                piper_tts: status_for(P0_PIPER_HU_ID, code),
                kokoro_tts: status_for(P0_KOKORO_ID, code),
                silero_vad: status_for(P0_SILERO_ID, code),
                asr_quality_host: if *code == "hu" { NY4_ASR_HOST } else { "" },
            };
        }
    }
    rows
}

/// Looks up one CFA4 language code.
pub fn language_row(code: &str) -> Option<LanguageRow> {
    language_matrix().into_iter().find(|r| r.code == code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_covers_exactly_35_codes_and_never_assumes_verified() {
        let rows = language_matrix();
        assert_eq!(rows.len(), 35);
        assert_eq!(CFA4_LANGUAGE_CODES.len(), 35);
        for (row, code) in rows.iter().zip(CFA4_LANGUAGE_CODES) {
            assert_eq!(row.code, code);
            assert_ne!(row.whisper_asr, SupportStatus::Verified);
            assert_ne!(row.piper_tts, SupportStatus::Verified);
            assert_ne!(row.kokoro_tts, SupportStatus::Verified);
            assert_ne!(row.silero_vad, SupportStatus::Verified);
        }
    }

    #[test]
    fn hungarian_tts_is_piper_only_and_asr_points_at_ny4() {
        let hu = language_row("hu").expect("hu is a CFA4 code");
        assert_eq!(hu.piper_tts, SupportStatus::Supported);
        assert_eq!(hu.kokoro_tts, SupportStatus::Unsupported);
        assert_eq!(hu.whisper_asr, SupportStatus::Supported);
        assert_eq!(hu.asr_quality_host, NY4_ASR_HOST);
        let kokoro = p0_language_coverage().iter().find(|c| c.model_id == P0_KOKORO_ID).expect("kokoro coverage");
        assert!(!kokoro.hu_supported);
        assert!(!kokoro.languages.contains(&"hu"));
    }

    #[test]
    fn unlisted_whisper_codes_stay_unsupported() {
        for code in ["en-au", "zh-hant", "sr-latn"] {
            let row = language_row(code).expect(code);
            assert_eq!(row.whisper_asr, SupportStatus::Unsupported, "{code}");
        }
        assert_eq!(language_row("en").unwrap().kokoro_tts, SupportStatus::Supported);
        assert_eq!(language_row("de").unwrap().piper_tts, SupportStatus::Unsupported);
        assert_eq!(language_row("ja").unwrap().silero_vad, SupportStatus::Supported);
    }
}
