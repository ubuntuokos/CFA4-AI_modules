//! Supported CFA4 language codes for the router's language filter (N8).
//!
//! The list is the 35 codes of `docs/ai/nyelvi-lefedettseg.toml` (CFA4-editor `i18n.py` `LANGUAGES`); a test in
//! `python/tests/test_ai_language_coverage.py` keeps the data file in step with the editor. A language is a
//! separate routing dimension: it is never part of a capability id.

/// The 35 supported language codes.
pub const SUPPORTED_LANGUAGES: [&str; 35] = [
    "en", "en-gb", "en-au", "hu", "de", "es", "fr", "it", "pt-br", "id", "ja", "ko", "zh-cn", "ru", "uk", "pl", "tr", "nl", "cs", "vi", "zh-hant", "el", "sv",
    "sr-latn", "bg", "ka", "da", "fi", "lt", "hr", "kk", "sl", "et", "sr", "te",
];

/// Whether `code` is one of the supported language codes.
pub fn is_supported_language(code: &str) -> bool {
    SUPPORTED_LANGUAGES.contains(&code)
}
