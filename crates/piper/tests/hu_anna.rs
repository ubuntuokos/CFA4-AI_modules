//! End-to-end check with a real voice; skipped unless the user-installed files are given:
//! `CFA4_PIPER_MODEL=/path/hu_HU-anna-medium.onnx` (+ `.onnx.json` next to it) and
//! `ORT_DYLIB_PATH=/path/libonnxruntime.so`. Without `CFA4_PIPER_MODEL` the voice is looked for in
//! `/opt/AI-modells/CFA4/piper/`. Needs the `ort` feature and `espeak-ng`.
#![cfg(feature = "ort")]

use cfa4_piper::{VoiceConfig, ort_runner::OrtVoice, phonemes_to_ids};
use std::path::PathBuf;
use std::time::Instant;

#[test]
fn synthesizes_hungarian() {
    let shared = PathBuf::from("/opt/AI-modells/CFA4/piper/hu_HU-anna-medium.onnx"); // AGENTS.md R9.1
    let Some(model) = std::env::var_os("CFA4_PIPER_MODEL").map(PathBuf::from).or_else(|| shared.is_file().then_some(shared)) else {
        eprintln!("CFA4_PIPER_MODEL not set and no voice in /opt/AI-modells/CFA4/piper, skipping");
        return;
    };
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
