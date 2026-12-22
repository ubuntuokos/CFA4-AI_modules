//! P0 TTS engine selection and Hungarian text gate (D3, AC-19).

use cfa4_ai_models::{P0_KOKORO_ID, P0_PIPER_HU_ID, select_tts_model};
use cfa4_tts_text::{Lang, Token, normalize};

use crate::error::{PipelineError, Result};

/// Engine chosen for one language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TtsChoice {
    pub model_id: &'static str,
    pub language: &'static str,
}

fn canon_lang(language: &str) -> String {
    language.trim().to_ascii_lowercase().replace('_', "-")
}

/// Picks the P0 TTS model. Hungarian is Piper `hu_HU-imre`. Kokoro-82M is refused for `hu`.
pub fn select_engine(language: &str) -> Result<TtsChoice> {
    let lang = canon_lang(language);
    if lang.is_empty() {
        return Err(PipelineError::Invalid("language is empty"));
    }
    if lang == "hu" || lang == "hu-hu" {
        return Ok(TtsChoice { model_id: P0_PIPER_HU_ID, language: "hu" });
    }
    match select_tts_model(&lang) {
        Ok(id) if id == P0_KOKORO_ID => Ok(TtsChoice { model_id: P0_KOKORO_ID, language: leak_known(&lang) }),
        Ok(id) => Ok(TtsChoice { model_id: id, language: leak_known(&lang) }),
        Err(_) => Err(PipelineError::LanguageUnsupported(language.to_owned())),
    }
}

fn leak_known(lang: &str) -> &'static str {
    crate::lang::CFA4_LANGUAGE_CODES.iter().copied().find(|c| *c == lang).unwrap_or("und")
}

/// Refuses a Kokoro request for Hungarian even if a caller names the model explicitly.
pub fn refuse_kokoro_hungarian(model_id: &str, language: &str) -> Result<()> {
    let lang = canon_lang(language);
    if model_id == P0_KOKORO_ID && (lang == "hu" || lang == "hu-hu") {
        return Err(PipelineError::KokoroHungarianRefused);
    }
    Ok(())
}

/// Hungarian TTS front end: numbers, dates, abbreviations, accents kept as letters.
pub fn prepare_hungarian(text: &str) -> Result<String> {
    if text.trim().is_empty() {
        return Err(PipelineError::Invalid("tts text is empty"));
    }
    let tokens = normalize(text, Lang::Hu).map_err(|_| PipelineError::Invalid("hungarian text is too long"))?;
    let mut out = String::new();
    for tok in tokens {
        match tok {
            Token::Word(w) => {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&w);
            }
            Token::Pause { .. } | Token::SentenceEnd | Token::SentenceEndWith(_) | Token::Punct(_) => {}
        }
    }
    if out.is_empty() {
        return Err(PipelineError::Invalid("hungarian text normalised to empty"));
    }
    Ok(out)
}

/// True when `text` still contains Hungarian ő or ű (accent gate).
pub fn has_hungarian_accents(text: &str) -> bool {
    text.chars().any(|c| matches!(c, 'ő' | 'ű' | 'Ő' | 'Ű' | 'ö' | 'ü' | 'ó' | 'ú' | 'á' | 'é' | 'í'))
}
