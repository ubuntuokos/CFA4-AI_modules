//! Audio / TTS / STT / Foley model choice through the existing [`RoutePort`] (K5).
//!
//! There is no separate audio model selector. Language rules stay: Hungarian TTS is Piper,
//! Kokoro-82M is refused for `hu`. The `cfa4.adapter/v1` registry lives in CFA4-editor
//! `crates/adapters` and is not copied here.

use cfa4_ai_jobs::prepare::{RouteChoice, RoutePort, route_capability};
use cfa4_ai_models::{P0_KOKORO_ID, P0_PIPER_HU_ID, P0_SILERO_ID, P0_WHISPER_ID};

use crate::error::{PipelineError, Result};
use crate::tts::TtsChoice;

/// RoutePort capability for TTS (`ai.route.explain` / `audio.tts` → AU-010).
pub const CAP_TTS: &str = "audio.tts";
/// RoutePort capability for Silero VAD.
pub const CAP_VAD: &str = "audio.vad";
/// RoutePort capability for Whisper ASR / STT.
pub const CAP_ASR: &str = "audio.asr";
/// RoutePort capability for Foley / SFX generation.
pub const CAP_FOLEY: &str = "sfx_gen";

fn canon_lang(language: &str) -> String {
    language.trim().to_ascii_lowercase().replace('_', "-")
}

fn leak_known(lang: &str) -> &'static str {
    crate::lang::CFA4_LANGUAGE_CODES.iter().copied().find(|c| *c == lang).unwrap_or("und")
}

/// True when `id` names a Piper implementation or the P0 Hungarian Piper model.
pub fn is_piper(id: &str) -> bool {
    let n = id.to_ascii_lowercase();
    n == P0_PIPER_HU_ID || n.contains("piper")
}

/// True when `id` names Kokoro-82M.
pub fn is_kokoro(id: &str) -> bool {
    let n = id.to_ascii_lowercase();
    n == P0_KOKORO_ID || n.contains("kokoro")
}

/// True when `id` names Silero VAD.
pub fn is_silero(id: &str) -> bool {
    let n = id.to_ascii_lowercase();
    n == P0_SILERO_ID || n.contains("silero")
}

/// True when `id` names Whisper ASR.
pub fn is_whisper(id: &str) -> bool {
    let n = id.to_ascii_lowercase();
    n == P0_WHISPER_ID || n.starts_with("whisper/") || n.contains("whisper")
}

fn map_tts_model(implementation: &str) -> &'static str {
    if is_piper(implementation) { P0_PIPER_HU_ID } else { P0_KOKORO_ID }
}

fn first_runnable(choices: &[RouteChoice], pred: impl Fn(&str) -> bool) -> Option<&RouteChoice> {
    choices.iter().find(|c| c.would_run && pred(&c.implementation))
}

/// Asks [`RoutePort`] what would run. Nothing is executed, reserved or downloaded.
pub async fn explain(route: &dyn RoutePort, capability: &str) -> Result<Vec<RouteChoice>> {
    route.explain(capability).await.map_err(|e| PipelineError::Runtime(e.to_string()))
}

/// TTS choice from RoutePort, with the Hungarian Piper / Kokoro-forbidden rule.
pub async fn select_tts(route: &dyn RoutePort, language: &str) -> Result<TtsChoice> {
    let lang = canon_lang(language);
    if lang.is_empty() {
        return Err(PipelineError::Invalid("language is empty"));
    }
    let plan = route_capability(route, CAP_TTS).await.map_err(|e| PipelineError::Runtime(e.to_string()))?;
    if lang == "hu" || lang == "hu-hu" {
        if let Some(c) = first_runnable(&plan.considered, is_piper) {
            let _ = c;
            return Ok(TtsChoice { model_id: P0_PIPER_HU_ID, language: "hu" });
        }
        if plan.considered.iter().any(|c| is_kokoro(&c.implementation)) {
            return Err(PipelineError::KokoroHungarianRefused);
        }
        return Err(PipelineError::LanguageUnsupported(language.to_owned()));
    }
    let kokoro_lang = cfa4_ai_models::audio::p0_language_coverage()
        .iter()
        .find(|c| c.model_id == P0_KOKORO_ID)
        .is_some_and(|c| c.languages.contains(&lang.as_str()) || (lang == "en-us" && c.languages.contains(&"en")));
    if kokoro_lang && first_runnable(&plan.considered, is_kokoro).is_some() {
        return Ok(TtsChoice { model_id: P0_KOKORO_ID, language: leak_known(if lang == "en-us" { "en" } else { &lang }) });
    }
    let Some(chosen) = plan.chosen.as_deref() else {
        return Err(PipelineError::LanguageUnsupported(language.to_owned()));
    };
    if is_kokoro(chosen) && !kokoro_lang {
        return Err(PipelineError::LanguageUnsupported(language.to_owned()));
    }
    Ok(TtsChoice { model_id: map_tts_model(chosen), language: leak_known(&lang) })
}

/// The caller's `model_id` must be the RoutePort choice for `capability` (or the same family).
pub async fn require_model(route: &dyn RoutePort, capability: &str, model_id: &str) -> Result<String> {
    let plan = route_capability(route, capability).await.map_err(|e| PipelineError::Runtime(e.to_string()))?;
    let Some(chosen) = plan.chosen else {
        return Err(PipelineError::Invalid("RoutePort chose no implementation for this capability"));
    };
    if model_id == chosen || family_match(model_id, &chosen) {
        return Ok(chosen);
    }
    Err(PipelineError::Invalid("model does not match the RoutePort choice"))
}

fn family_match(model_id: &str, chosen: &str) -> bool {
    (is_piper(model_id) && is_piper(chosen))
        || (is_kokoro(model_id) && is_kokoro(chosen))
        || (is_silero(model_id) && is_silero(chosen))
        || (is_whisper(model_id) && is_whisper(chosen))
        || model_id == chosen
}

/// True when the caller's TTS model and the language choice name the same engine family.
pub fn family_match_tts(model_id: &str, chosen: &str) -> bool {
    (is_piper(model_id) && is_piper(chosen)) || (is_kokoro(model_id) && is_kokoro(chosen)) || model_id == chosen
}

/// Foley / SFX: RoutePort chooses; the request model must match.
pub async fn select_foley(route: &dyn RoutePort, model_id: &str) -> Result<String> {
    require_model(route, CAP_FOLEY, model_id).await
}
