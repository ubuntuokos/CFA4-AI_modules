//! End-to-end check with a real voice; skipped unless the user-installed files are given:
//! `CFA4_PIPER_MODEL=/path/hu_HU-anna-medium.onnx` (+ `.onnx.json` next to it; default
//! `/opt/AI-modells/CFA4/piper/hu_HU-anna-medium.onnx`) and
//! `ORT_DYLIB_PATH=/path/libonnxruntime.so`. Needs the `ort` feature and `espeak-ng`.
#![cfg(feature = "ort")]

use cfa4_piper::{VoiceConfig, ort_runner::OrtVoice, phonemes_to_ids};
use std::path::PathBuf;
use std::time::Instant;

/// `$CFA4_MODELS_DIR` if absolute, else the owner's one model folder.
fn models_root() -> PathBuf {
    std::env::var_os("CFA4_MODELS_DIR").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| PathBuf::from("/opt/AI-modells/CFA4"))
}

#[test]
fn synthesizes_hungarian() {
    // `CFA4_PIPER_MODEL`, else the owner's one model folder `/opt/AI-modells/CFA4/piper/hu_HU-anna-medium.onnx`
    let model = std::env::var_os("CFA4_PIPER_MODEL").map(PathBuf::from).unwrap_or_else(|| models_root().join("piper/hu_HU-anna-medium.onnx"));
    if !model.is_file() {
        eprintln!("{} not found (set CFA4_PIPER_MODEL), skipping", model.display());
        return;
    }
    let json_path = PathBuf::from(format!("{}.json", model.display()));
    let config = VoiceConfig::parse(&std::fs::read_to_string(&json_path).expect("config file")).expect("config");
    let voice_code = config.espeak_voice.clone().expect("espeak voice");
    // The espeak-ng call layer (NY-2b-1, a separate PR) is not a dependency yet: call the program directly.
    let Ok(out) = std::process::Command::new("espeak-ng").args(["-q", "--ipa", "-v", &voice_code, "Szia, világ! Ez egy magyar mondat."]).output() else {
        eprintln!("espeak-ng not installed, skipping");
        return;
    };
    let ipa = String::from_utf8_lossy(&out.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    let ids = phonemes_to_ids(&config, &ipa).expect("ids");
    assert!(ids.missing.is_empty(), "phonemes without an id: {:?}", ids.missing);
    let mut voice = OrtVoice::load(&model, config.clone(), 4).expect("load");
    let _ = voice.synthesize(&ids.ids, None).expect("warm-up");
    let t = Instant::now();
    let pcm = voice.synthesize(&ids.ids, None).expect("synthesize");
    let secs = pcm.len() as f64 / f64::from(config.sample_rate);
    let rtf = t.elapsed().as_secs_f64() / secs;
    eprintln!("hu_anna: {secs:.2} s audio, RTF {rtf:.3}");
    assert!(secs > 0.5 && secs < 20.0, "implausible length {secs}");
    let peak = pcm.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.05 && peak <= 1.5, "implausible peak {peak}");
    assert!(pcm.iter().all(|v| v.is_finite()));
}
