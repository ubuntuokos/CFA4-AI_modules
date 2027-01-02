//! AI-MOVE 2b (VAD): the worker's answer equals the in-process `SileroVad` on the same audio.
//!
//! Needs the real Silero VAD model; never downloads. Looks for it in `$CFA4_MODELS_DIR/silero-vad/`,
//! then `/opt/AI-modells/CFA4/silero-vad/` (the only place test models are downloaded to), then `<repo>/target/models/silero-vad/` (the user's own download). Without it the test prints
//! SKIPPED and passes. The audio is CFA4's built-in voice between two silences (generated).
#![cfg(feature = "silero")]

use std::io::Cursor;
use std::path::{Path, PathBuf};

use cfa4_ai_protocol::{Message, MessageReader};
use cfa4_speech::vad::SilenceParams;
use cfa4_speech::vad::silero::{self, SileroVad, WINDOW};
use cfa4_speech::{SAMPLE_RATE, SpeechError, Transcriber, seconds_tick};
use cfa4_speech_worker::serve;

fn models_dir() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = std::env::var_os("CFA4_MODELS_DIR").map(PathBuf::from).into_iter().collect();
    roots.push(PathBuf::from("/opt/AI-modells/CFA4")); // the owner's test-model directory (docs/testing.md §6)
    roots.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/models"));
    roots.into_iter().find(|r| silero::installed(r))
}

/// The built-in voice at 16 kHz with two seconds of silence on both sides.
fn audio() -> Vec<f32> {
    let voice = cfa4_tts::voice(cfa4_tts::default_voice_id()).expect("built-in voice");
    let a = voice.synthesize(cfa4_tts::SAMPLE_SENTENCE, &cfa4_tts::Params::default()).expect("synthesis");
    let ratio = f64::from(a.sample_rate) / f64::from(SAMPLE_RATE);
    let n = (a.samples.len() as f64 / ratio) as usize;
    let lead = SAMPLE_RATE as usize * 2;
    let mut out = vec![0.0f32; lead];
    out.extend((0..n).map(|i| {
        let x = i as f64 * ratio;
        let (i0, f) = (x as usize, (x - x.floor()) as f32);
        let (a0, a1) = (a.samples.get(i0).copied().unwrap_or(0.0), a.samples.get(i0 + 1).copied().unwrap_or(0.0));
        a0 + (a1 - a0) * f
    }));
    out.extend(vec![0.0f32; lead]);
    out
}

/// Output buffer size offered to the worker.
const OUT_LEN: usize = 8 << 20;

fn no_transcriber(_: &Path, id: &str) -> Result<std::sync::Arc<dyn Transcriber>, SpeechError> {
    Err(SpeechError::UnknownModel(id.into()))
}

#[test]
fn worker_answer_equals_the_in_process_model() {
    let Some(models) = models_dir() else {
        eprintln!("SKIPPED: the Silero VAD model is not on this machine");
        return;
    };
    let audio = audio();
    let bytes: Vec<u8> = audio.iter().flat_map(|v| v.to_le_bytes()).collect();
    let shm = tempfile::tempdir().unwrap();
    std::fs::write(shm.path().join("cfa4-ai-a1"), &bytes).unwrap();
    std::fs::write(shm.path().join("cfa4-ai-o1"), vec![0u8; OUT_LEN]).unwrap();
    let buffer = |name: &str, len: usize, kind: &str, format: &str| serde_json::json!({ "shm": name, "offset": 0, "len": len, "kind": kind, "format": format });
    let lines = [
        serde_json::json!({ "type": "hello", "id": 1, "protocol": { "min": 1, "max": 3 }, "host": "test" }),
        serde_json::json!({ "type": "load", "id": 2, "impl": "silero-vad", "device": "cpu", "weights_dir": models.to_str().unwrap() }),
        serde_json::json!({
            "type": "run", "id": 3, "job": "v1", "impl": "silero-vad", "device": "cpu", "tier": "standard",
            "params": { "min_silence": 0.5, "padding": 0.0 },
            "inputs": { "audio": buffer("/cfa4-ai-a1", bytes.len(), "audio", "pcm-f32") },
            "outputs": { "vad": buffer("/cfa4-ai-o1", OUT_LEN, "json", "utf8-json") },
        }),
        serde_json::json!({ "type": "shutdown", "id": 4 }),
    ];
    let input = lines.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n") + "\n";
    let mut out = Vec::new();
    serve(Cursor::new(input), &mut out, &no_transcriber, shm.path()).unwrap();
    let mut r = MessageReader::new(Cursor::new(out));
    let mut replies = Vec::new();
    while let Some(m) = r.next_message().unwrap() {
        replies.push(m);
    }
    let kinds: Vec<_> = replies.iter().map(Message::kind).collect();
    assert_eq!(kinds, ["caps", "loaded", "result"], "{replies:?}");
    let Message::Result(res) = &replies[2] else { unreachable!() };
    let len = usize::try_from(res.outputs["vad"].len).unwrap();
    let written = std::fs::read(shm.path().join("cfa4-ai-o1")).unwrap();
    let got: serde_json::Value = serde_json::from_slice(&written[..len]).unwrap();

    // the same audio through the model in this process
    let vad = SileroVad::load(&models).unwrap();
    let want_p = vad.probabilities(&audio).unwrap();
    let want_voiced = silero::voiced(&want_p);
    let params = SilenceParams { threshold_db: None, min_silence: seconds_tick(0.5), padding: seconds_tick(0.0) };
    let want_silence = silero::silence_regions(&vad, &audio, &params).unwrap();

    assert_eq!(got["window_samples"], WINDOW);
    assert_eq!(got["sample_rate"], SAMPLE_RATE);
    let got_p: Vec<f32> = serde_json::from_value(got["probabilities"].clone()).unwrap();
    assert_eq!(got_p, want_p, "the same model on the same audio gives the same probabilities");
    let got_voiced: Vec<bool> = serde_json::from_value(got["voiced"].clone()).unwrap();
    assert_eq!(got_voiced, want_voiced);
    let got_silence: Vec<(i64, i64)> =
        got["silence"].as_array().unwrap().iter().map(|r| (r["start"].as_i64().unwrap(), r["duration"].as_i64().unwrap())).collect();
    let want_silence: Vec<(i64, i64)> = want_silence.iter().map(|(s, d)| (s.0, d.0)).collect();
    assert_eq!(got_silence, want_silence);
    assert_eq!(got_silence.len(), 2, "the two leads: {got_silence:?}");
}
