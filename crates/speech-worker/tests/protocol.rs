//! The worker over an in-memory connection with a fixed transcriber (no model needed).

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use cfa4_ai_protocol::{Message, MessageReader};
use cfa4_project::{Transcript, Word};
use cfa4_speech::{FixedTranscriber, SpeechError, Transcriber};
use cfa4_speech_worker::serve;

fn loader(_: &Path, id: &str) -> Result<Arc<dyn Transcriber>, SpeechError> {
    if id != "fixed" {
        return Err(SpeechError::NotInstalled(id.into()));
    }
    let mut t = Transcript { language: "en".into(), ..Default::default() };
    t.words.push(Word { text: "hello".into(), start: cfa4_time::Tick(0), end: cfa4_time::Tick(1_000_000), speaker: None, confidence: 1.0 });
    Ok(Arc::new(FixedTranscriber { transcript: t, id: "fixed".into() }))
}

fn run(lines: &[String], dir: &Path) -> Vec<Message> {
    let input = lines.join("\n") + "\n";
    let mut out = Vec::new();
    serve(Cursor::new(input), &mut out, &loader, dir).unwrap();
    let mut r = MessageReader::new(Cursor::new(out));
    let mut v = Vec::new();
    while let Some(m) = r.next_message().unwrap() {
        v.push(m);
    }
    v
}

#[test]
fn hello_load_run_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let audio: Vec<u8> = (0..16_000u32).flat_map(|_| 0.0f32.to_le_bytes()).collect();
    std::fs::write(dir.path().join("cfa4-ai-a1"), &audio).unwrap();
    std::fs::write(dir.path().join("cfa4-ai-o1"), vec![0u8; 65_536]).unwrap();
    let lines = vec![
        r#"{"type":"hello","id":1,"protocol":{"min":1,"max":3},"host":"test"}"#.to_string(),
        r#"{"type":"load","id":2,"impl":"fixed","device":"cpu","weights_dir":"/models"}"#.to_string(),
        r#"{"type":"load","id":3,"impl":"whisper-base","device":"cpu","weights_dir":"/models"}"#.to_string(),
        r#"{"type":"run","id":4,"job":"j1","impl":"fixed","device":"cpu","tier":"standard","params":{},"inputs":{"audio":{"shm":"/cfa4-ai-a1","offset":0,"len":64000,"kind":"audio","format":"pcm-f32"}},"outputs":{"transcript":{"shm":"/cfa4-ai-o1","offset":0,"len":65536,"kind":"json","format":"utf8-json"}}}"#.to_string(),
        r#"{"type":"run","id":5,"job":"j2","impl":"fixed","device":"cpu","tier":"standard","params":{"max_speakers":0},"inputs":{"audio":{"shm":"/cfa4-ai-a1","offset":0,"len":64000,"kind":"audio","format":"pcm-f32"}},"outputs":{"transcript":{"shm":"/cfa4-ai-o1","offset":0,"len":65536,"kind":"json","format":"utf8-json"}}}"#.to_string(),
        r#"{"type":"shutdown","id":6}"#.to_string(),
    ];
    let out = run(&lines, dir.path());
    let kinds: Vec<_> = out.iter().map(Message::kind).collect();
    assert_eq!(kinds, ["caps", "loaded", "error", "progress", "progress", "result", "error"]);
    let Message::Error(e) = &out[2] else { panic!() };
    assert_eq!(e.code, cfa4_ai_protocol::ErrorCode::ModelMissing);
    let Message::Result(r) = &out[5] else { panic!() };
    let len = usize::try_from(r.outputs["transcript"].len).unwrap();
    let bytes = std::fs::read(dir.path().join("cfa4-ai-o1")).unwrap();
    let t: Transcript = serde_json::from_slice(&bytes[..len]).unwrap();
    assert_eq!(t.words.len(), 1);
    assert_eq!(t.source, "fixed");
    let Message::Error(e) = &out[6] else { panic!() };
    assert_eq!(e.code, cfa4_ai_protocol::ErrorCode::InvalidInput);
}

#[test]
fn hostile_buffers_are_refused_not_panics() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("cfa4-ai-a1"), [0u8; 8]).unwrap();
    std::fs::write(dir.path().join("cfa4-ai-o1"), [0u8; 8]).unwrap();
    let lines = vec![
        r#"{"type":"load","id":1,"impl":"fixed","device":"cpu","weights_dir":"/m"}"#.to_string(),
        // audio buffer longer than its segment
        r#"{"type":"run","id":2,"job":"j","impl":"fixed","device":"cpu","tier":"standard","params":{},"inputs":{"audio":{"shm":"/cfa4-ai-a1","offset":4,"len":64,"kind":"audio","format":"pcm-f32"}},"outputs":{"transcript":{"shm":"/cfa4-ai-o1","offset":0,"len":8,"kind":"json","format":"utf8-json"}}}"#.to_string(),
        // output too small for the transcript
        r#"{"type":"run","id":4,"job":"j","impl":"fixed","device":"cpu","tier":"standard","params":{},"inputs":{"audio":{"shm":"/cfa4-ai-a1","offset":0,"len":8,"kind":"audio","format":"pcm-f32"}},"outputs":{"transcript":{"shm":"/cfa4-ai-o1","offset":0,"len":8,"kind":"json","format":"utf8-json"}}}"#.to_string(),
    ];
    let out = run(&lines, dir.path());
    let errors = out.iter().filter(|m| matches!(m, Message::Error(_))).count();
    assert_eq!(errors, 2);
}

#[test]
fn a_segment_name_that_escapes_the_directory_ends_the_session_with_a_protocol_error() {
    let dir = tempfile::tempdir().unwrap();
    let line = r#"{"type":"run","id":3,"job":"j","impl":"fixed","device":"cpu","tier":"standard","params":{},"inputs":{"audio":{"shm":"/cfa4-ai-../x","offset":0,"len":4,"kind":"audio","format":"pcm-f32"}},"outputs":{"transcript":{"shm":"/cfa4-ai-o1","offset":0,"len":8,"kind":"json","format":"utf8-json"}}}"#;
    let mut out = Vec::new();
    let r = serve(Cursor::new(format!("{line}\n")), &mut out, &loader, dir.path());
    assert!(r.is_err());
}

/// A detector that calls every window with the first sample above 0.5 speech.
struct FixedVad;

impl cfa4_speech_worker::VoiceDetector for FixedVad {
    fn probabilities(&self, audio: &[f32]) -> Result<Vec<f32>, SpeechError> {
        Ok(audio.chunks(512).map(|w| if w.iter().any(|v| v.abs() > 0.5) { 0.9 } else { 0.0 }).collect())
    }
}

fn vad_loader(dir: &Path) -> Result<Arc<dyn cfa4_speech_worker::VoiceDetector>, SpeechError> {
    if dir.as_os_str() == "/missing" {
        return Err(SpeechError::NotInstalled("silero-vad".into()));
    }
    Ok(Arc::new(FixedVad))
}

#[test]
fn vad_load_run_gives_windows_and_silence() {
    let dir = tempfile::tempdir().unwrap();
    // 1 s of speech-like samples, 1.5 s of silence, 1 s of speech-like samples (16 kHz).
    let samples: Vec<f32> = (0..16_000).map(|_| 0.9).chain((0..24_000).map(|_| 0.0)).chain((0..16_000).map(|_| 0.9)).collect();
    let audio: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
    std::fs::write(dir.path().join("cfa4-ai-a1"), &audio).unwrap();
    std::fs::write(dir.path().join("cfa4-ai-o1"), vec![0u8; 1 << 20]).unwrap();
    let lines = [
        r#"{"type":"hello","id":1,"protocol":{"min":1,"max":3},"host":"test"}"#.to_string(),
        r#"{"type":"load","id":2,"impl":"silero-vad","device":"cpu","weights_dir":"/missing"}"#.to_string(),
        r#"{"type":"load","id":3,"impl":"silero-vad","device":"cpu","weights_dir":"/models"}"#.to_string(),
        format!(
            r#"{{"type":"run","id":4,"job":"v1","impl":"silero-vad","device":"cpu","tier":"standard","params":{{"min_silence":0.5,"padding":0.1}},"inputs":{{"audio":{{"shm":"/cfa4-ai-a1","offset":0,"len":{},"kind":"audio","format":"pcm-f32"}}}},"outputs":{{"vad":{{"shm":"/cfa4-ai-o1","offset":0,"len":1048576,"kind":"json","format":"utf8-json"}}}}}}"#,
            audio.len()
        ),
        r#"{"type":"shutdown","id":5}"#.to_string(),
    ];
    let input = lines.join("\n") + "\n";
    let mut out = Vec::new();
    cfa4_speech_worker::serve_with_vad(Cursor::new(input), &mut out, &loader, &vad_loader, dir.path()).unwrap();
    let mut r = MessageReader::new(Cursor::new(out));
    let mut v = Vec::new();
    while let Some(m) = r.next_message().unwrap() {
        v.push(m);
    }
    let kinds: Vec<_> = v.iter().map(Message::kind).collect();
    assert_eq!(kinds, ["caps", "error", "loaded", "result"]);
    let Message::Caps(c) = &v[0] else { panic!() };
    assert!(c.impls.iter().any(|i| i == "silero-vad"));
    let Message::Error(e) = &v[1] else { panic!() };
    assert_eq!(e.code, cfa4_ai_protocol::ErrorCode::ModelMissing);
    let Message::Result(res) = &v[3] else { panic!() };
    let len = usize::try_from(res.outputs["vad"].len).unwrap();
    let bytes = std::fs::read(dir.path().join("cfa4-ai-o1")).unwrap();
    let j: serde_json::Value = serde_json::from_slice(&bytes[..len]).unwrap();
    assert_eq!(j["window_samples"], 512);
    assert_eq!(j["probabilities"].as_array().unwrap().len(), 56_000usize.div_ceil(512));
    let silence = j["silence"].as_array().unwrap();
    assert_eq!(silence.len(), 1, "{silence:?}");
    let tick = |x: &serde_json::Value| x.as_i64().unwrap();
    let (start, dur) = (tick(&silence[0]["start"]), tick(&silence[0]["duration"]));
    let per_sample = cfa4_speech::seconds_tick(1.0).0 / 16_000;
    // about 1 s .. 2.5 s of silence, each side trimmed by 0.1 s padding and the 32 ms window grid
    assert!(start > 16_000 * per_sample && start < 18_000 * per_sample, "start {start}");
    assert!(dur > 20_000 * per_sample && dur < 24_000 * per_sample, "duration {dur}");
}
