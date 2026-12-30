//! The real engine (feature `ort`): normalizer, espeak-ng, Piper ids and ONNX Runtime.

use std::path::Path;

use cfa4_ai_protocol::ErrorCode;
use cfa4_piper::ort_runner::OrtVoice;
use cfa4_piper::phonemes_to_ids;
use cfa4_tts_text::{ESPEAK_DEFAULT_TIMEOUT, Lang, Token, espeak_phonemize_sentence, normalize};

use crate::{Engine, EngineError, Scales, Speech};

/// Silence after a sentence, in milliseconds.
const SENTENCE_GAP_MS: u32 = 180;
/// Longest total pause the text may add, in milliseconds (10 minutes).
const MAX_SILENCE_MS: u64 = 600_000;

fn fail(code: ErrorCode, message: impl Into<String>) -> EngineError {
    EngineError { code, message: message.into() }
}

/// The text front end of an espeak voice code; others are `None` until their normalizer exists (NY-2b-3).
fn language(espeak_voice: &str) -> Option<Lang> {
    match espeak_voice {
        "hu" => Some(Lang::Hu),
        "de" => Some(Lang::De),
        "nl" => Some(Lang::Nl),
        "pl" => Some(Lang::Pl),
        "ru" => Some(Lang::Ru),
        "uk" => Some(Lang::Uk),
        "tr" => Some(Lang::Tr),
        "cs" => Some(Lang::Cs),
        "sv" => Some(Lang::Sv),
        "da" => Some(Lang::Da),
        "fi" => Some(Lang::Fi),
        "el" => Some(Lang::El),
        "bg" => Some(Lang::Bg),
        "sr" => Some(Lang::Sr),
        "sl" => Some(Lang::Sl),
        "et" => Some(Lang::Et),
        "lt" => Some(Lang::Lt),
        "ka" => Some(Lang::Ka),
        "kk" => Some(Lang::Kk),
        "vi" => Some(Lang::Vi),
        "id" => Some(Lang::Id),
        "te" => Some(Lang::Te),
        "hr" => Some(Lang::Hr),
        "en-us" | "en" => Some(Lang::EnUs),
        "en-gb" => Some(Lang::EnGb),
        _ => None,
    }
}

/// Finds the voice files whose name, lower-cased with `_` written as `-`, is `id` (the `impl` tail).
fn find_voice(dir: &Path, id: &str) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let mut entries = std::fs::read_dir(dir).ok()?.flatten().take(10_000);
    entries.find_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let stem = name.strip_suffix(".onnx")?;
        let normalized = stem.to_ascii_lowercase().replace('_', "-");
        let json = dir.join(format!("{stem}.onnx.json"));
        (normalized == id && e.path().is_file() && json.is_file()).then(|| (e.path(), json))
    })
}

/// A Piper voice on ONNX Runtime.
pub struct PiperEngine {
    voice: OrtVoice,
    lang: Lang,
    espeak_voice: String,
}

/// Loads `<dir>/<voice>.onnx` and `<voice>.onnx.json`.
///
/// # Errors
/// `model_missing` when a file is absent, `unsupported` for a language without a text front end,
/// `model_error` when the runtime or the model cannot be loaded.
pub fn load(dir: &Path, voice: &str) -> Result<Box<dyn Engine>, EngineError> {
    let (model, json) = find_voice(dir, voice).ok_or_else(|| {
        fail(ErrorCode::ModelMissing, format!("the voice `{voice}` is not installed (needs <voice>.onnx and <voice>.onnx.json in the models directory)"))
    })?;
    let text = std::fs::read_to_string(&json).map_err(|e| fail(ErrorCode::ModelError, e.to_string()))?;
    let config = cfa4_piper::VoiceConfig::parse(&text).map_err(|e| fail(ErrorCode::ModelError, e.to_string()))?;
    let espeak_voice = config
        .espeak_voice
        .clone()
        .filter(|_| config.phoneme_type.as_deref() != Some("text"))
        .ok_or_else(|| fail(ErrorCode::Unsupported, "only espeak-phoneme voices are supported"))?;
    let lang = language(&espeak_voice).ok_or_else(|| fail(ErrorCode::Unsupported, format!("no text front end for the language `{espeak_voice}` yet")))?;
    let voice = OrtVoice::load(&model, config, 4).map_err(|e| fail(ErrorCode::ModelError, e.to_string()))?;
    Ok(Box::new(PiperEngine { voice, lang, espeak_voice }))
}

impl PiperEngine {
    fn sentence(&mut self, words: &mut Vec<String>, speaker: Option<i64>, out: &mut Vec<f32>) -> Result<(), EngineError> {
        if words.is_empty() {
            return Ok(());
        }
        let text = words.join(" ");
        words.clear();
        let ipa = espeak_phonemize_sentence("espeak-ng", &self.espeak_voice, &text, ESPEAK_DEFAULT_TIMEOUT)
            .map_err(|e| fail(ErrorCode::ModelError, e.to_string()))?;
        let ids = phonemes_to_ids(&self.voice.config, &ipa).map_err(|e| fail(ErrorCode::InvalidInput, e.to_string()))?;
        if !ids.missing.is_empty() {
            return Err(fail(ErrorCode::ModelError, format!("the voice has no ids for the phonemes {:?}", ids.missing)));
        }
        let pcm = self.voice.synthesize(&ids.ids, speaker).map_err(|e| fail(ErrorCode::ModelError, e.to_string()))?;
        out.extend(pcm);
        Ok(())
    }

    fn silence(&self, millis: u32, out: &mut Vec<f32>, total: &mut u64) -> Result<(), EngineError> {
        *total += u64::from(millis);
        if *total > MAX_SILENCE_MS {
            return Err(fail(ErrorCode::InvalidInput, "too much silence in the text"));
        }
        let n = u64::from(self.voice.config.sample_rate) * u64::from(millis) / 1000;
        out.resize(out.len() + usize::try_from(n).map_err(|e| fail(ErrorCode::InvalidInput, e.to_string()))?, 0.0);
        Ok(())
    }
}

impl Engine for PiperEngine {
    fn speak(&mut self, text: &str, speaker: Option<i64>, speed: f32) -> Result<Speech, EngineError> {
        self.speak_scaled(text, speaker, speed, Scales::default())
    }

    fn speak_scaled(&mut self, text: &str, speaker: Option<i64>, speed: f32, scales: Scales) -> Result<Speech, EngineError> {
        let c = &mut self.voice.config;
        let own = (c.length_scale, c.noise_scale, c.noise_w);
        c.length_scale = scales.length.unwrap_or(own.0) / speed;
        c.noise_scale = scales.noise.unwrap_or(own.1);
        c.noise_w = scales.noise_w.unwrap_or(own.2);
        let result = self.speak_inner(text, speaker);
        let c = &mut self.voice.config;
        (c.length_scale, c.noise_scale, c.noise_w) = own;
        result
    }
}

impl PiperEngine {
    fn speak_inner(&mut self, text: &str, speaker: Option<i64>) -> Result<Speech, EngineError> {
        let tokens = normalize(text, self.lang).map_err(|e| fail(ErrorCode::InvalidInput, e.to_string()))?;
        let (mut pcm, mut words, mut silent) = (Vec::new(), Vec::<String>::new(), 0u64);
        for t in tokens {
            match t {
                Token::Word(w) => words.push(w),
                Token::Punct(c) => {
                    if let (Some(last), true) = (words.last_mut(), matches!(c, ',' | ';' | ':')) {
                        last.push(c);
                    }
                }
                Token::SentenceEnd | Token::SentenceEndWith(_) => {
                    self.sentence(&mut words, speaker, &mut pcm)?;
                    self.silence(SENTENCE_GAP_MS, &mut pcm, &mut silent)?;
                }
                Token::Pause { millis } => {
                    self.sentence(&mut words, speaker, &mut pcm)?;
                    self.silence(millis, &mut pcm, &mut silent)?;
                }
            }
        }
        self.sentence(&mut words, speaker, &mut pcm)?;
        Ok(Speech { pcm, sample_rate: self.voice.config.sample_rate })
    }
}
