//! P0 audio/voice catalogue entries and the SHA-256 / licence / language gates
//! (AUDIO-LAYER F3). Catalogue load never downloads (R4.7). Language coverage is
//! explicit: Kokoro-82M does not list `hu`.

use std::path::Path;

use crate::acceptance::Acceptances;
use crate::catalog::Catalog;
use crate::error::ModelError;
use crate::format::ModelFormat;
use crate::hash::{Sha256Hex, sha256_file};
use crate::import::Scanner;
use crate::license::{LicenseInfo, LicenseText};
use crate::record::{Artifact, ModelId, ModelRecord, Revision, Source};
use crate::state::{ModelState, SourceStatus, SourceTrust};

/// Piper Hungarian P0 TTS (D3): MIT engine chain, CC0 dataset.
pub const P0_PIPER_HU_ID: &str = "piper/hu_hu-imre-medium";
/// Multilingual Whisper ggml ASR.
pub const P0_WHISPER_ID: &str = "whisper/ggml-base";
/// Silero VAD.
pub const P0_SILERO_ID: &str = "silero/vad";
/// Kokoro-82M TTS; `hu` is not supported.
pub const P0_KOKORO_ID: &str = "kokoro/82m";
/// P1 optional TTS / Voice Design candidate. Licence NOT VERIFIED (plan E-05).
pub const P1_QWEN3_TTS_ID: &str = "qwen3-tts-1.7b";
/// P1 optional TTS / clone candidate. Non-commercial weights (docs/ai/README.md).
pub const P1_F5_TTS_ID: &str = "f5-tts-v1";
/// Optional clone candidate. CC-BY-NC-4.0 (ADR 0024); never hard-blocked (U1).
pub const P1_OMNIVOICE_ID: &str = "omnivoice";

/// Language coverage of one catalogue model. `validated` stays false until a
/// measurement exists; listing a language is not a quality claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioLanguageCoverage {
    pub model_id: &'static str,
    pub languages: &'static [&'static str],
    pub hu_supported: bool,
}

const PIPER_LANGS: &[&str] = &["hu"];
const WHISPER_LANGS: &[&str] = &[
    "en", "en-gb", "hu", "de", "es", "fr", "it", "pt-br", "id", "ja", "ko", "zh-cn", "ru", "uk", "pl", "tr", "nl", "cs", "vi", "el", "sv", "sr", "bg", "ka",
    "da", "fi", "lt", "hr", "kk", "sl", "et", "te",
];
const SILERO_LANGS: &[&str] = &["*"];
/// Kokoro-82M v1.0 voices: no Hungarian (NYELVI-LEFEDETTSEG, D3).
const KOKORO_LANGS: &[&str] = &["en", "en-gb", "es", "fr", "it", "pt-br", "ja", "zh-cn"];

/// Coverage table for the P0 audio models.
pub fn p0_language_coverage() -> &'static [AudioLanguageCoverage] {
    &[
        AudioLanguageCoverage { model_id: P0_PIPER_HU_ID, languages: PIPER_LANGS, hu_supported: true },
        AudioLanguageCoverage { model_id: P0_WHISPER_ID, languages: WHISPER_LANGS, hu_supported: true },
        AudioLanguageCoverage { model_id: P0_SILERO_ID, languages: SILERO_LANGS, hu_supported: true },
        AudioLanguageCoverage { model_id: P0_KOKORO_ID, languages: KOKORO_LANGS, hu_supported: false },
    ]
}

fn license(weights: &str, dataset: &str, code: &str, deps: &str) -> Result<LicenseInfo, ModelError> {
    Ok(LicenseInfo {
        weights: LicenseText::new(weights)?,
        dataset: LicenseText::new(dataset)?,
        code: LicenseText::new(code)?,
        dependencies: LicenseText::new(deps)?,
    })
}

fn artifact(file_name: &str, format: ModelFormat, sha256: &str, size_bytes: u64) -> Result<Artifact, ModelError> {
    Ok(Artifact { file_name: file_name.into(), format, sha256: Sha256Hex::parse(sha256)?, size_bytes, precision: None, quantization: None })
}

fn record(id: &str, family: &str, revision: &str, url: &str, license: LicenseInfo, art: Artifact, capabilities: &[&str]) -> Result<ModelRecord, ModelError> {
    let rec = ModelRecord {
        id: ModelId::new(id)?,
        family: family.into(),
        revision: Revision::new(revision)?,
        source: Source { url: url.into(), trust: SourceTrust::Canonical, status: SourceStatus::Ok },
        license,
        artifacts: vec![art],
        capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
        state: ModelState::Discovered,
        vram_mib: None,
        behaviour: None,
        ram_mib: None,
    };
    rec.validate()?;
    Ok(rec)
}

/// In-memory P0 catalogue. Opening it never touches the network and never downloads.
pub fn p0_audio_catalog() -> Result<Catalog, ModelError> {
    let mut cat = Catalog::new();
    cat.insert(record(
        P0_PIPER_HU_ID,
        "Piper",
        "a60bfb1358818a92675b3a2d9d48fb8ea47035c1",
        "https://huggingface.co/rhasspy/piper-voices/resolve/a60bfb1358818a92675b3a2d9d48fb8ea47035c1/hu/hu_HU/imre/medium/hu_HU-imre-medium.onnx",
        license("MIT", "CC0", "MIT", "MIT")?,
        artifact("hu_HU-imre-medium.onnx", ModelFormat::Onnx, "af7d98e2031b4f00cf3693cafc47b0b5347f23c28cd6a5957a693f76d7202c2d", 63_201_294)?,
        &["tts"],
    )?)?;
    cat.insert(record(
        P0_WHISPER_ID,
        "Whisper",
        "5359861c739e955e79d9a303bcbc70fb988958b1",
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin",
        license("MIT", "MIT", "MIT", "MIT")?,
        artifact("ggml-base.bin", ModelFormat::Ggml, "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe", 147_951_465)?,
        &["asr"],
    )?)?;
    cat.insert(record(
        P0_SILERO_ID,
        "Silero",
        "v6.2.1",
        "https://github.com/snakers4/silero-vad/raw/bfdc0193023f121ea5b3cc7b176dbed570a68a59/src/silero_vad/data/silero_vad.onnx",
        license("MIT", "MIT", "MIT", "MIT")?,
        artifact("silero_vad.onnx", ModelFormat::Onnx, "1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3", 2_327_524)?,
        &["vad"],
    )?)?;
    cat.insert(record(
        P0_KOKORO_ID,
        "Kokoro",
        "a6dbdf66fbecf893d749d3d80300d8457a8a666f",
        "https://huggingface.co/hexgrad/Kokoro-82M/resolve/a6dbdf66fbecf893d749d3d80300d8457a8a666f/kokoro-v0_19.onnx",
        license("Apache-2.0", "Apache-2.0", "Apache-2.0", "Apache-2.0")?,
        artifact("kokoro-v0_19.onnx", ModelFormat::Onnx, "ebef42457f7efee9b60b4f1d5aec7692f2925923948a0d7a2a49d2c9edf57e49", 345_554_732)?,
        &["tts"],
    )?)?;
    Ok(cat)
}

/// Always refuses: CFA4 never fetches a model or runtime on its own (R4.7).
pub fn refuse_auto_download() -> Result<(), ModelError> {
    Err(ModelError::AutoDownloadRefused)
}

/// Picks the P0 TTS model for `language`. Hungarian selects Piper `hu_HU-imre`;
/// Kokoro-82M is refused for `hu`.
pub fn select_tts_model(language: &str) -> Result<&'static str, ModelError> {
    let lang = language.trim().to_ascii_lowercase();
    if lang.is_empty() {
        return Err(ModelError::Invalid { field: "language", reason: "empty" });
    }
    if lang == "hu" || lang == "hu-hu" || lang == "hu_hu" {
        return Ok(P0_PIPER_HU_ID);
    }
    let kokoro_ok = KOKORO_LANGS.iter().any(|l| *l == lang);
    if kokoro_ok {
        return Ok(P0_KOKORO_ID);
    }
    Err(ModelError::LanguageUnsupported(language.to_owned()))
}

/// Hashes `path` and requires an exact match with `expected`. A missing file or a
/// missing/short hash is refused.
pub fn verify_sha256(path: &Path, expected: Option<&str>) -> Result<Sha256Hex, ModelError> {
    let Some(hex) = expected.filter(|s| !s.is_empty()) else {
        return Err(ModelError::HashMismatch(path.display().to_string()));
    };
    let want = Sha256Hex::parse(hex)?;
    let (got, _) = sha256_file(path)?;
    if got != want {
        return Err(ModelError::HashMismatch(path.display().to_string()));
    }
    Ok(got)
}

/// SHA-256, optional modelscan, and the one-time licence acceptance gate.
/// `license_accepted` is the caller's record of the user's gesture; this function
/// never writes an acceptance (that stays `human_only`).
pub fn admit_audio_model(
    rec: &ModelRecord,
    path: &Path,
    acceptances: &Acceptances,
    license_accepted: bool,
    scanner: Option<&dyn Scanner>,
) -> Result<(), ModelError> {
    rec.validate()?;
    let art = rec.artifacts.first().ok_or(ModelError::Invalid { field: "artifacts", reason: "need 1 to 64" })?;
    verify_sha256(path, Some(art.sha256.as_str()))?;
    if art.format.scan_required() {
        let Some(scanner) = scanner else {
            return Err(ModelError::Invalid { field: "modelscan", reason: "required for this format" });
        };
        match scanner.scan(path) {
            crate::import::ScanOutcome::Clean => {}
            _ => return Err(ModelError::Invalid { field: "modelscan", reason: "not clean" }),
        }
    }
    if rec.license.warnings().is_empty() {
        return Ok(());
    }
    if license_accepted || acceptances.is_accepted(rec, None) {
        return Ok(());
    }
    Err(ModelError::NotAccepted(rec.id.as_str().to_owned()))
}

/// Metadata of one optional P1 Voice Studio model. No weight, no hash pin, no download (R4.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct P1VoiceModelMeta {
    pub model_id: &'static str,
    pub family: &'static str,
    /// Weights licence as currently claimed; `NOASSERTION` when the plan marks it NOT VERIFIED.
    pub license_weights: &'static str,
    /// `CC-BY-NC*` or unclear terms: warn and ask for one acceptance; never a hard block (U1 / D1).
    pub license_warning: bool,
    pub requires_one_time_acceptance: bool,
    /// Clone / conversion models need an active `human_only` `voice_consent` (M6, AC-25).
    pub requires_voice_consent: bool,
    pub capabilities: &'static [&'static str],
}

const P1_QWEN_CAPS: &[&str] = &["tts", "voice_design"];
const P1_F5_CAPS: &[&str] = &["tts", "voice_clone"];
const P1_OMNI_CAPS: &[&str] = &["tts", "voice_clone"];

/// In-memory P1 Voice Studio catalogue. Opening it never downloads and never bundles weights.
pub fn p1_voice_models() -> &'static [P1VoiceModelMeta] {
    &[
        P1VoiceModelMeta {
            model_id: P1_QWEN3_TTS_ID,
            family: "Qwen3-TTS",
            license_weights: "NOASSERTION",
            license_warning: true,
            requires_one_time_acceptance: true,
            requires_voice_consent: false,
            capabilities: P1_QWEN_CAPS,
        },
        P1VoiceModelMeta {
            model_id: P1_F5_TTS_ID,
            family: "F5-TTS",
            license_weights: "CC-BY-NC",
            license_warning: true,
            requires_one_time_acceptance: true,
            requires_voice_consent: true,
            capabilities: P1_F5_CAPS,
        },
        P1VoiceModelMeta {
            model_id: P1_OMNIVOICE_ID,
            family: "OmniVoice",
            license_weights: "CC-BY-NC-4.0",
            license_warning: true,
            requires_one_time_acceptance: true,
            requires_voice_consent: true,
            capabilities: P1_OMNI_CAPS,
        },
    ]
}

/// Looks up one P1 metadata row.
pub fn p1_voice_model(model_id: &str) -> Option<&'static P1VoiceModelMeta> {
    p1_voice_models().iter().find(|m| m.model_id == model_id)
}

/// U1 / MODEL-MANAGER-001 D1: non-commercial and `NOASSERTION` weights warn; they never hard-block.
/// The caller must pass the user's one-time acceptance. This function never writes it (`human_only`).
pub fn admit_p1_voice_model(model_id: &str, license_accepted: bool) -> Result<&'static P1VoiceModelMeta, ModelError> {
    let Some(meta) = p1_voice_model(model_id) else {
        return Err(ModelError::Invalid { field: "model_id", reason: "unknown P1 voice model" });
    };
    if meta.license_warning && !license_accepted {
        return Err(ModelError::NotAccepted(meta.model_id.to_owned()));
    }
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acceptance::Scope;
    use crate::license::LicensePart;
    use std::io::Write;

    fn temp(tag: &str, bytes: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cfa4-audio-cat-{}-{tag}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("m.bin");
        std::fs::File::create(&p).and_then(|mut f| f.write_all(bytes)).unwrap();
        p
    }

    #[test]
    fn catalog_load_never_downloads() {
        let cat = p0_audio_catalog().unwrap();
        assert_eq!(cat.len(), 4);
        assert!(refuse_auto_download().is_err());
        assert!(matches!(refuse_auto_download(), Err(ModelError::AutoDownloadRefused)));
        let piper = cat.get(&ModelId::new(P0_PIPER_HU_ID).unwrap()).unwrap();
        assert_eq!(piper.state, ModelState::Discovered);
        assert!(!piper.state.usable());
    }

    #[test]
    fn missing_or_wrong_sha256_is_refused() {
        let path = temp("hash", b"abc");
        assert!(verify_sha256(&path, None).is_err());
        assert!(verify_sha256(&path, Some("")).is_err());
        assert!(verify_sha256(&path, Some(&"0".repeat(64))).is_err());
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_sha256(&path, Some(good)).is_ok());
        assert!(verify_sha256(Path::new("/nonexistent/cfa4-audio-model"), Some(good)).is_err());
    }

    #[test]
    fn hungarian_tts_selects_piper_and_rejects_kokoro() {
        assert_eq!(select_tts_model("hu").unwrap(), P0_PIPER_HU_ID);
        assert_eq!(select_tts_model("hu_HU").unwrap(), P0_PIPER_HU_ID);
        assert_ne!(select_tts_model("hu").unwrap(), P0_KOKORO_ID);
        let cov = p0_language_coverage();
        let kokoro = cov.iter().find(|c| c.model_id == P0_KOKORO_ID).unwrap();
        assert!(!kokoro.hu_supported);
        assert!(!kokoro.languages.contains(&"hu"));
        assert_eq!(select_tts_model("en").unwrap(), P0_KOKORO_ID);
    }

    #[test]
    fn nc_and_noassertion_need_acceptance_until_true() {
        let mut rec = p0_audio_catalog().unwrap().get(&ModelId::new(P0_PIPER_HU_ID).unwrap()).unwrap().clone();
        rec.license.weights = LicenseText::new("CC-BY-NC-4.0").unwrap();
        rec.artifacts[0].sha256 = Sha256Hex::parse("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").unwrap();
        rec.artifacts[0].size_bytes = 3;
        rec.artifacts[0].format = ModelFormat::Onnx;
        rec.artifacts[0].file_name = "m.bin".into();
        let path = temp("nc", b"abc");
        let acc = Acceptances::new();
        assert!(matches!(admit_audio_model(&rec, &path, &acc, false, None), Err(ModelError::NotAccepted(_))));
        assert!(admit_audio_model(&rec, &path, &acc, true, None).is_ok());

        rec.license.weights = LicenseText::new("NOASSERTION").unwrap();
        assert!(rec.license.warnings().contains(&LicensePart::Weights));
        assert!(matches!(admit_audio_model(&rec, &path, &acc, false, None), Err(ModelError::NotAccepted(_))));
        let mut acc2 = Acceptances::new();
        assert!(acc2.accept(&rec, Scope::Everywhere, 1, "nc"));
        assert!(admit_audio_model(&rec, &path, &acc2, false, None).is_ok());
    }

    #[test]
    fn p1_nc_and_noassertion_warn_and_need_one_acceptance() {
        assert!(refuse_auto_download().is_err());
        let models = p1_voice_models();
        assert_eq!(models.len(), 3);
        for m in models {
            assert!(m.license_warning);
            assert!(m.requires_one_time_acceptance);
            assert!(matches!(admit_p1_voice_model(m.model_id, false), Err(ModelError::NotAccepted(_))));
            assert!(admit_p1_voice_model(m.model_id, true).is_ok());
        }
        let qwen = p1_voice_model(P1_QWEN3_TTS_ID).unwrap();
        assert_eq!(qwen.license_weights, "NOASSERTION");
        assert!(!qwen.requires_voice_consent);
        let f5 = p1_voice_model(P1_F5_TTS_ID).unwrap();
        assert!(f5.license_weights.starts_with("CC-BY-NC"));
        assert!(f5.requires_voice_consent);
        let omni = p1_voice_model(P1_OMNIVOICE_ID).unwrap();
        assert_eq!(omni.license_weights, "CC-BY-NC-4.0");
        assert!(omni.requires_voice_consent);
        assert!(p1_voice_model("missing").is_none());
    }
}
