//! The worker over an in-memory connection with a fixed engine (no model needed).

use std::io::Cursor;
use std::path::Path;

use cfa4_ai_protocol::{ErrorCode, Message, MessageReader};
use cfa4_piper_worker::{Engine, EngineError, Scales, Speech, serve};

struct Fixed;

impl Engine for Fixed {
    fn speak(&mut self, text: &str, _speaker: Option<i64>, speed: f32) -> Result<Speech, EngineError> {
        if text == "boom" {
            return Err(EngineError { code: ErrorCode::Unsupported, message: "no front end".into() });
        }
        let n = (100.0 / speed) as usize;
        Ok(Speech { pcm: vec![0.25; n], sample_rate: 22_050 })
    }
}

fn loader(_: &Path, voice: &str) -> Result<Box<dyn Engine>, EngineError> {
    if voice != "fixed" {
        return Err(EngineError { code: ErrorCode::ModelMissing, message: format!("{voice} missing") });
    }
    Ok(Box::new(Fixed))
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

fn run_line(id: u32, text_seg: &str, params: &str) -> String {
    format!(
        r#"{{"type":"run","id":{id},"job":"j{id}","impl":"piper-fixed","device":"cpu","tier":"standard","params":{params},"inputs":{{"text":{{"shm":"{text_seg}","offset":0,"len":20,"kind":"json"}}}},"outputs":{{"audio":{{"shm":"/cfa4-ai-a","offset":0,"len":4096,"kind":"audio","format":"pcm-f32"}},"info":{{"shm":"/cfa4-ai-i","offset":0,"len":256,"kind":"json"}}}}}}"#
    )
}

#[test]
fn hello_load_run_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let text = br#"{"text":"hello"}"#;
    let mut padded = text.to_vec();
    padded.resize(20, b' ');
    std::fs::write(dir.path().join("cfa4-ai-t"), &padded).unwrap();
    let mut boom = br#"{"text":"boom"}"#.to_vec();
    boom.resize(20, b' ');
    std::fs::write(dir.path().join("cfa4-ai-b"), &boom).unwrap();
    std::fs::write(dir.path().join("cfa4-ai-a"), vec![0u8; 4096]).unwrap();
    std::fs::write(dir.path().join("cfa4-ai-i"), vec![0u8; 256]).unwrap();
    let lines = vec![
        r#"{"type":"hello","id":1,"protocol":{"min":1,"max":3},"host":"test"}"#.to_string(),
        r#"{"type":"load","id":2,"impl":"piper-fixed","device":"cpu","weights_dir":"/models"}"#.to_string(),
        r#"{"type":"load","id":3,"impl":"piper-other","device":"cpu","weights_dir":"/models"}"#.to_string(),
        r#"{"type":"load","id":4,"impl":"gpt-fixed","device":"cpu","weights_dir":"/models"}"#.to_string(),
        run_line(5, "/cfa4-ai-t", "{}"),
        run_line(6, "/cfa4-ai-t", r#"{"speed":4}"#),
        run_line(7, "/cfa4-ai-b", "{}"),
        r#"{"type":"shutdown","id":8}"#.to_string(),
    ];
    let out = run(&lines, dir.path());
    let kinds: Vec<_> = out.iter().map(Message::kind).collect();
    assert_eq!(kinds, ["caps", "loaded", "error", "error", "result", "error", "error"]);
    let Message::Error(e) = &out[2] else { panic!() };
    assert_eq!(e.code, ErrorCode::ModelMissing);
    let Message::Error(e) = &out[3] else { panic!() };
    assert_eq!(e.code, ErrorCode::Unsupported);
    let Message::Result(r) = &out[4] else { panic!() };
    assert_eq!(r.outputs["audio"].len, 400);
    let info: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("cfa4-ai-i")).unwrap()[..usize::try_from(r.outputs["info"].len).unwrap()]).unwrap();
    assert_eq!(info["sample_rate"], 22_050);
    assert_eq!(info["samples"], 100);
    let audio = std::fs::read(dir.path().join("cfa4-ai-a")).unwrap();
    assert_eq!(f32::from_le_bytes([audio[0], audio[1], audio[2], audio[3]]), 0.25);
    let Message::Error(e) = &out[5] else { panic!() };
    assert_eq!(e.code, ErrorCode::InvalidInput, "speed 4 is out of range");
    let Message::Error(e) = &out[6] else { panic!() };
    assert_eq!(e.code, ErrorCode::Unsupported, "engine errors keep their code");
}

/// Echoes the scales it was given as samples, so the test sees what reached the engine.
struct Echo;

impl Engine for Echo {
    fn speak(&mut self, _: &str, _: Option<i64>, speed: f32) -> Result<Speech, EngineError> {
        Ok(Speech { pcm: vec![speed], sample_rate: 22_050 })
    }

    fn speak_scaled(&mut self, _: &str, _: Option<i64>, speed: f32, s: Scales) -> Result<Speech, EngineError> {
        let pcm = vec![speed, s.length.unwrap_or(-1.0), s.noise.unwrap_or(-1.0), s.noise_w.unwrap_or(-1.0)];
        Ok(Speech { pcm, sample_rate: 22_050 })
    }
}

fn run_params(dir: &Path, params: &str, echo: bool) -> Message {
    let mut text = br#"{"text":"hello"}"#.to_vec();
    text.resize(20, b' ');
    std::fs::write(dir.join("cfa4-ai-t"), &text).unwrap();
    std::fs::write(dir.join("cfa4-ai-a"), vec![0u8; 4096]).unwrap();
    std::fs::write(dir.join("cfa4-ai-i"), vec![0u8; 256]).unwrap();
    let lines = [r#"{"type":"load","id":1,"impl":"piper-fixed","device":"cpu","weights_dir":"/models"}"#.to_string(), run_line(2, "/cfa4-ai-t", params)];
    let loader = move |d: &Path, v: &str| if echo { Ok(Box::new(Echo) as Box<dyn Engine>) } else { loader(d, v) };
    let mut out = Vec::new();
    serve(Cursor::new(lines.join("\n") + "\n"), &mut out, &loader, dir).unwrap();
    let mut r = MessageReader::new(Cursor::new(out));
    r.next_message().unwrap().unwrap();
    r.next_message().unwrap().unwrap()
}

#[test]
fn scales_reach_the_engine_and_bad_ones_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let reply = run_params(dir.path(), r#"{"length_scale":1.25,"noise_scale":0,"noise_w":2.0}"#, true);
    assert_eq!(reply.kind(), "result");
    let audio = std::fs::read(dir.path().join("cfa4-ai-a")).unwrap();
    let got: Vec<f32> = audio.chunks_exact(4).take(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    assert_eq!(got, [1.0, 1.25, 0.0, 2.0]);

    for bad in [r#"{"length_scale":0.4}"#, r#"{"noise_scale":-0.1}"#, r#"{"noise_w":2.1}"#, r#"{"noise_w":"0.8"}"#] {
        let Message::Error(e) = run_params(dir.path(), bad, true) else { panic!("{bad}") };
        assert_eq!(e.code, ErrorCode::InvalidInput, "{bad}");
    }

    // an engine without these settings refuses them instead of ignoring them
    let Message::Error(e) = run_params(dir.path(), r#"{"noise_w":0.8}"#, false) else { panic!() };
    assert_eq!(e.code, ErrorCode::Unsupported);
}
