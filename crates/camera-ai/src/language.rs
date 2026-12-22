//! CFA4 language codes for Camera AI Intelligence.
//!
//! The five capabilities are language-independent (numeric / geometric). Narrative labels stay
//! stable ids; the Qt catalog translates UI strings. An unknown language is refused: there is
//! no silent fallback (CFA4-AI-NYELVI-LEFEDETTSEG 1.1 / 1.2).

/// The 35 CFA4 language codes (`python/cfa4_qt/i18n.py` `LANGUAGES`).
pub const SUPPORTED_LANGUAGES: &[&str] = &[
    "en", "en-gb", "en-au", "hu", "de", "es", "fr", "it", "pt-br", "id", "ja", "ko", "zh-cn", "ru", "uk", "pl", "tr", "nl", "cs", "vi", "zh-hant", "el", "sv",
    "sr-latn", "bg", "ka", "da", "fi", "lt", "hr", "kk", "sl", "et", "sr", "te",
];

/// Camera AI capabilities do not need ASR, translation or TTS models.
pub const LANGUAGE_INDEPENDENT: bool = true;

/// Whether `code` is one of the 35 supported language codes.
pub fn is_supported(code: &str) -> bool {
    SUPPORTED_LANGUAGES.contains(&code)
}

/// Accept a requested language, or refuse it. Empty means the default `en`.
pub fn resolve(code: Option<&str>) -> Result<&'static str, crate::error::CameraAiError> {
    let raw = code.unwrap_or("en");
    SUPPORTED_LANGUAGES.iter().copied().find(|c| *c == raw).ok_or_else(|| crate::error::CameraAiError::UnknownLanguage(raw.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_language_resolves_and_unknown_is_refused() {
        assert_eq!(SUPPORTED_LANGUAGES.len(), 35);
        for code in SUPPORTED_LANGUAGES {
            assert_eq!(resolve(Some(code)).unwrap(), *code);
        }
        assert_eq!(resolve(None).unwrap(), "en");
        let err = resolve(Some("xx")).unwrap_err();
        assert_eq!(err.code(), "CAMAI_LANGUAGE");
        const { assert!(LANGUAGE_INDEPENDENT) };
    }
}
