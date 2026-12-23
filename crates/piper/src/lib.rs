//! Piper/VITS voices: config parsing, phoneme-to-id mapping and ONNX inference.
//!
//! A Piper voice is two user-downloaded files: `<voice>.onnx` and `<voice>.onnx.json`
//! (CFA4 never distributes models; the user accepts the terms and downloads them,
//! with a pinned SHA-256, R4.7). [`VoiceConfig`] reads the JSON, [`phonemes_to_ids`]
//! turns espeak-ng IPA (`cfa4_tts_text::espeak_phonemize_sentence`, NY-2b-1) into the
//! model's input ids, and (feature `ort`) [`ort_runner::OrtVoice`] runs the model.
//!
//! The id sequence is the one the voices were trained with: `^`, pad, then each
//! phoneme's ids each followed by pad, then `$`. A phoneme missing from the voice's
//! map is **reported** ([`Ids::missing`]), never silently dropped (no silent fallback).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

#[cfg(feature = "ort")]
pub mod ort_runner;

use serde::Deserialize;
use std::collections::BTreeMap;

/// Largest accepted voice config (bytes).
pub const MAX_CONFIG_BYTES: usize = 1024 * 1024;
/// Most phoneme ids accepted for one sentence.
pub const MAX_IDS: usize = 16 * 1024;

/// Piper voice errors.
#[derive(Debug, thiserror::Error)]
pub enum PiperError {
    /// The voice config is larger than [`MAX_CONFIG_BYTES`].
    #[error("voice config too large")]
    ConfigTooLarge,
    /// The voice config is not valid Piper JSON.
    #[error("invalid voice config: {0}")]
    Config(String),
    /// The map has no id for `^`, `_` or `$`.
    #[error("voice map lacks the special symbol {0:?}")]
    MissingSpecial(char),
    /// The sentence needs more than [`MAX_IDS`] ids.
    #[error("sentence too long for the voice")]
    TooLong,
    /// The ONNX Runtime step failed.
    #[error("inference failed: {0}")]
    Inference(String),
}

#[derive(Debug, Deserialize)]
struct RawAudio {
    sample_rate: u32,
}

#[derive(Debug, Default, Deserialize)]
struct RawInference {
    noise_scale: Option<f32>,
    length_scale: Option<f32>,
    noise_w: Option<f32>,
}

#[derive(Debug, Default, Deserialize)]
struct RawEspeak {
    voice: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawConfig {
    audio: RawAudio,
    #[serde(default)]
    inference: RawInference,
    #[serde(default)]
    espeak: RawEspeak,
    #[serde(default)]
    phoneme_type: Option<String>,
    #[serde(default = "one")]
    num_speakers: u32,
    phoneme_id_map: BTreeMap<String, Vec<i64>>,
}

fn one() -> u32 {
    1
}

/// The settings of one Piper voice (from `<voice>.onnx.json`).
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceConfig {
    /// Output sample rate in Hz.
    pub sample_rate: u32,
    /// Default noise scale.
    pub noise_scale: f32,
    /// Default length scale (speaking speed; larger is slower).
    pub length_scale: f32,
    /// Default noise width.
    pub noise_w: f32,
    /// Number of speakers (1 = single speaker).
    pub num_speakers: u32,
    /// espeak-ng voice code, when the voice uses espeak phonemes.
    pub espeak_voice: Option<String>,
    /// `espeak` or `text` (`None` when absent).
    pub phoneme_type: Option<String>,
    phoneme_id_map: BTreeMap<String, Vec<i64>>,
}

/// Phoneme ids of one sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ids {
    /// The model input.
    pub ids: Vec<i64>,
    /// Phonemes the voice has no id for, in order (never silently dropped).
    pub missing: Vec<char>,
}

impl VoiceConfig {
    /// Parses a Piper voice config.
    ///
    /// # Errors
    /// [`PiperError::ConfigTooLarge`], [`PiperError::Config`] or [`PiperError::MissingSpecial`].
    pub fn parse(json: &str) -> Result<Self, PiperError> {
        if json.len() > MAX_CONFIG_BYTES {
            return Err(PiperError::ConfigTooLarge);
        }
        let raw: RawConfig = serde_json::from_str(json).map_err(|e| PiperError::Config(e.to_string()))?;
        for c in ['^', '_', '$'] {
            if raw.phoneme_id_map.get(&c.to_string()).is_none_or(Vec::is_empty) {
                return Err(PiperError::MissingSpecial(c));
            }
        }
        if raw.audio.sample_rate == 0 || raw.num_speakers == 0 {
            return Err(PiperError::Config("zero sample rate or speaker count".into()));
        }
        Ok(Self {
            sample_rate: raw.audio.sample_rate,
            noise_scale: raw.inference.noise_scale.unwrap_or(0.667),
            length_scale: raw.inference.length_scale.unwrap_or(1.0),
            noise_w: raw.inference.noise_w.unwrap_or(0.8),
            num_speakers: raw.num_speakers,
            espeak_voice: raw.espeak.voice,
            phoneme_type: raw.phoneme_type,
            phoneme_id_map: raw.phoneme_id_map,
        })
    }

    /// Whether the voice has ids for `phoneme`.
    #[must_use]
    pub fn has_phoneme(&self, phoneme: char) -> bool {
        self.phoneme_id_map.contains_key(phoneme.encode_utf8(&mut [0; 4]) as &str)
    }
}

/// Maps espeak-ng IPA text to the model's input ids (`^`, pad, (phoneme ids, pad)\*, `$`).
/// Whitespace between words is a phoneme too (`" "` in the map); phonemes without an id
/// are listed in [`Ids::missing`].
///
/// # Errors
/// [`PiperError::TooLong`] past [`MAX_IDS`].
pub fn phonemes_to_ids(config: &VoiceConfig, phonemes: &str) -> Result<Ids, PiperError> {
    let get = |k: &str| config.phoneme_id_map.get(k).map_or(&[][..], Vec::as_slice);
    let pad = get("_");
    let mut ids: Vec<i64> = Vec::new();
    ids.extend_from_slice(get("^"));
    ids.extend_from_slice(pad);
    let mut missing = Vec::new();
    for ch in phonemes.chars() {
        let mut buf = [0u8; 4];
        match config.phoneme_id_map.get(&*ch.encode_utf8(&mut buf)) {
            Some(v) => {
                ids.extend_from_slice(v);
                ids.extend_from_slice(pad);
            }
            None => missing.push(ch),
        }
        if ids.len() > MAX_IDS {
            return Err(PiperError::TooLong);
        }
    }
    ids.extend_from_slice(get("$"));
    Ok(Ids { ids, missing })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CFG: &str = r#"{"audio":{"sample_rate":22050},"espeak":{"voice":"hu"},"phoneme_type":"espeak",
        "inference":{"noise_scale":0.5,"length_scale":1.1,"noise_w":0.9},"num_speakers":1,
        "phoneme_id_map":{"_":[0],"^":[1],"$":[2]," ":[3],"a":[14],"b":[15],"ˈ":[120],"aː":[7]}}"#;

    #[test]
    fn parses_config() {
        let c = VoiceConfig::parse(CFG).expect("config");
        assert_eq!((c.sample_rate, c.num_speakers), (22050, 1));
        assert_eq!(c.espeak_voice.as_deref(), Some("hu"));
        assert!((c.length_scale - 1.1).abs() < 1e-6);
        assert!(c.has_phoneme('a') && !c.has_phoneme('z'));
    }

    #[test]
    fn id_sequence_is_bos_pad_phoneme_pad_eos() {
        let c = VoiceConfig::parse(CFG).expect("config");
        let r = phonemes_to_ids(&c, "ab a").expect("ids");
        assert_eq!(r.ids, [1, 0, 14, 0, 15, 0, 3, 0, 14, 0, 2]);
        assert!(r.missing.is_empty());
    }

    #[test]
    fn missing_phonemes_are_reported_not_dropped_silently() {
        let c = VoiceConfig::parse(CFG).expect("config");
        let r = phonemes_to_ids(&c, "azb").expect("ids");
        assert_eq!(r.missing, ['z']);
        assert_eq!(r.ids, [1, 0, 14, 0, 15, 0, 2]);
    }

    #[test]
    fn defaults_and_rejections() {
        let c = VoiceConfig::parse(r#"{"audio":{"sample_rate":16000},"phoneme_id_map":{"_":[0],"^":[1],"$":[2]}}"#).expect("config");
        assert!((c.noise_scale - 0.667).abs() < 1e-6 && (c.noise_w - 0.8).abs() < 1e-6);
        assert!(matches!(VoiceConfig::parse("{"), Err(PiperError::Config(_))));
        assert!(matches!(VoiceConfig::parse(r#"{"audio":{"sample_rate":1},"phoneme_id_map":{"_":[0]}}"#), Err(PiperError::MissingSpecial('^'))));
        assert!(matches!(VoiceConfig::parse(r#"{"audio":{"sample_rate":0},"phoneme_id_map":{"_":[0],"^":[1],"$":[2]}}"#), Err(PiperError::Config(_))));
        assert!(matches!(VoiceConfig::parse(&" ".repeat(MAX_CONFIG_BYTES + 1)), Err(PiperError::ConfigTooLarge)));
    }

    #[test]
    fn long_sentences_are_bounded() {
        let c = VoiceConfig::parse(CFG).expect("config");
        assert!(matches!(phonemes_to_ids(&c, &"a".repeat(MAX_IDS)), Err(PiperError::TooLong)));
    }
}
