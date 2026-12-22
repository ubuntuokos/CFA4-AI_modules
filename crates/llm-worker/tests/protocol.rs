//! The worker over an in-memory connection with a fake engine (no llama-server needed).

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Cursor, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cfa4_ai_protocol::{ErrorCode, Message, MessageReader};
use cfa4_llm_worker::{Backend, Chunk, Finish, GenError, LoadError, Model, serve};
use serde_json::Value;

type Script = Arc<Mutex<VecDeque<Result<Vec<(bool, String)>, GenError>>>>;

/// A fake engine: every `generate` call plays the next script entry ((is_answer, text) pieces).
struct Fake {
    script: Script,
    finish: String,
    wait_for_cancel: bool,
    seen: Arc<Mutex<Vec<Value>>>,
}

impl Model for Fake {
    fn generate(&mut self, body: &Value, deadline: Instant, sink: &mut dyn FnMut(Chunk<'_>) -> bool) -> Result<Finish, GenError> {
        self.seen.lock().unwrap().push(body.clone());
        if self.wait_for_cancel {
            loop {
                if !sink(Chunk::Answer("x")) {
                    return Err(GenError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(5));
                if Instant::now() > deadline {
                    return Err(GenError::Timeout);
                }
            }
        }
        let next = self.script.lock().unwrap().pop_front().unwrap_or(Ok(vec![]));
        for (answer, text) in next? {
            let chunk = if answer { Chunk::Answer(&text) } else { Chunk::Reasoning(&text) };
            if !sink(chunk) {
                return Err(GenError::Cancelled);
            }
        }
        Ok(Finish { reason: self.finish.clone(), prompt_tokens: Some(3), completion_tokens: Some(4) })
    }
}

struct FakeBackend {
    script: Script,
    finish: String,
    wait_for_cancel: bool,
    seen: Arc<Mutex<Vec<Value>>>,
    fail_load: Option<fn() -> LoadError>,
}

impl Backend for FakeBackend {
    fn load(&self, dir: &Path, _device: cfa4_ai_protocol::Device, _abort: &dyn Fn() -> bool) -> Result<Box<dyn Model>, LoadError> {
        if let Some(f) = self.fail_load {
            return Err(f());
        }
        if dir.to_string_lossy().contains("missing") {
            return Err(LoadError::Missing("no model".into()));
        }
        Ok(Box::new(Fake { script: self.script.clone(), finish: self.finish.clone(), wait_for_cancel: self.wait_for_cancel, seen: self.seen.clone() }))
    }
}

fn backend(script: Vec<Result<Vec<(bool, String)>, GenError>>) -> (Box<FakeBackend>, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let b = FakeBackend { script: Arc::new(Mutex::new(script.into())), finish: "stop".into(), wait_for_cancel: false, seen: seen.clone(), fail_load: None };
    (Box::new(b), seen)
}

fn parse(out: Vec<u8>) -> Vec<Message> {
    let mut r = MessageReader::new(Cursor::new(out));
    let mut v = Vec::new();
    while let Some(m) = r.next_message().unwrap() {
        v.push(m);
    }
    v
}

fn run(lines: &[String], dir: &Path, b: Box<dyn Backend>) -> Vec<Message> {
    let has_run = lines.iter().any(|l| l.contains(r#""type":"run""#));
    if !has_run {
        let input = lines.join("\n") + "\n";
        let mut out = Vec::new();
        serve(Cursor::new(input), &mut out, b, dir).unwrap();
        return parse(out);
    }
    // A closed input counts as the host leaving, so runs need a live connection; an `unload`
    // after the last line marks the end of the replies (it is answered with `stats`).
    let (mut host, mut rd, t) = live(b, dir);
    for l in lines.iter().filter(|l| !l.contains(r#""type":"shutdown""#)) {
        writeln!(host, "{l}").unwrap();
    }
    writeln!(host, r#"{{"type":"unload","id":98,"impl":"llm-llamacpp"}}"#).unwrap();
    let mut v = Vec::new();
    loop {
        let m = next(&mut rd);
        let done = matches!(m, Message::Stats(_));
        v.push(m);
        if done {
            break;
        }
    }
    writeln!(host, "{SHUTDOWN}").unwrap();
    t.join().unwrap();
    v
}

fn hello(max: u32) -> String {
    format!(r#"{{"type":"hello","id":1,"protocol":{{"min":1,"max":{max}}},"host":"test"}}"#)
}
const LOAD: &str = r#"{"type":"load","id":2,"impl":"llm-llamacpp","device":"cpu","weights_dir":"/models/ok"}"#;
const SHUTDOWN: &str = r#"{"type":"shutdown","id":99}"#;

fn run_line(id: u64, job: &str, params: &str) -> String {
    format!(
        r#"{{"type":"run","id":{id},"job":"{job}","impl":"llm-llamacpp","device":"cpu","tier":"final","params":{params},"inputs":{{"prompt":{{"shm":"/cfa4-ai-in","offset":0,"len":PLEN,"kind":"json","format":"utf8-json"}}}},"outputs":{{"text":{{"shm":"/cfa4-ai-out","offset":0,"len":65536,"kind":"json","format":"utf8-json"}}}}}}"#
    )
}

fn prepare(dir: &Path, prompt: &str) -> usize {
    std::fs::write(dir.join("cfa4-ai-in"), prompt).unwrap();
    std::fs::write(dir.join("cfa4-ai-out"), vec![0u8; 65_536]).unwrap();
    prompt.len()
}

fn with_len(line: String, n: usize) -> String {
    line.replace("PLEN", &n.to_string())
}

const PROMPT: &str = r#"{"messages":[{"role":"user","content":"hi"}]}"#;

fn output(dir: &Path, m: &Message) -> Value {
    let Message::Result(r) = m else { panic!("not a result: {m:?}") };
    let len = usize::try_from(r.outputs["text"].len).unwrap();
    let bytes = std::fs::read(dir.join("cfa4-ai-out")).unwrap();
    serde_json::from_slice(&bytes[..len]).unwrap()
}

#[test]
fn hello_load_run_streams_and_returns_text() {
    let dir = tempfile::tempdir().unwrap();
    let n = prepare(dir.path(), PROMPT);
    let (b, seen) = backend(vec![Ok(vec![(false, "think".into()), (true, "Hel".into()), (true, "lo".into())])]);
    let lines =
        vec![hello(5), LOAD.to_string(), with_len(run_line(3, "j1", r#"{"max_tokens":50,"temperature":0.5,"thinking":false}"#), n), SHUTDOWN.to_string()];
    let out = run(&lines, dir.path(), b);
    let kinds: Vec<_> = out.iter().map(Message::kind).collect();
    assert_eq!(kinds.first(), Some(&"caps"));
    assert_eq!(kinds.get(1), Some(&"loaded"));
    assert_eq!(kinds.iter().rev().nth(1), Some(&"result"));
    let Message::Caps(c) = &out[0] else { panic!() };
    assert_eq!(c.protocol, 5);
    assert!(c.features.as_ref().unwrap().contains(&cfa4_ai_protocol::Feature::Stream));
    // The partial messages carry every piece in order, thinking on its own channel.
    let mut answer = String::new();
    let mut reasoning = String::new();
    let mut last_seq = None;
    for m in &out {
        if let Message::Partial(p) = m {
            assert!(last_seq.is_none_or(|s| p.seq > s));
            last_seq = Some(p.seq);
            if p.channel.is_some() { reasoning.push_str(&p.text) } else { answer.push_str(&p.text) }
        }
    }
    assert_eq!((answer.as_str(), reasoning.as_str()), ("Hello", "think"));
    let res = output(dir.path(), out.iter().rev().find(|m| matches!(m, Message::Result(_))).unwrap());
    assert_eq!(res["text"], "Hello");
    assert_eq!(res["reasoning"], "think");
    assert_eq!(res["finish_reason"], "stop");
    assert_eq!(res["usage"]["completion_tokens"], 4);
    let body = seen.lock().unwrap()[0].clone();
    assert_eq!(body["max_tokens"], 50);
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
    assert_eq!(body["stream"], true);
}

#[test]
fn old_protocol_gets_no_partials_and_no_stream_feature() {
    let dir = tempfile::tempdir().unwrap();
    let n = prepare(dir.path(), PROMPT);
    let (b, _) = backend(vec![Ok(vec![(true, "ok".into())])]);
    let lines = vec![hello(4), LOAD.to_string(), with_len(run_line(3, "j1", "{}"), n), SHUTDOWN.to_string()];
    let out = run(&lines, dir.path(), b);
    assert!(out.iter().all(|m| !matches!(m, Message::Partial(_))));
    let Message::Caps(c) = &out[0] else { panic!() };
    assert!(!c.features.as_ref().is_some_and(|f| f.contains(&cfa4_ai_protocol::Feature::Stream)));
    assert_eq!(output(dir.path(), out.iter().rev().find(|m| matches!(m, Message::Result(_))).unwrap())["text"], "ok");
}

#[test]
fn load_errors_are_mapped() {
    let dir = tempfile::tempdir().unwrap();
    let (b, _) = backend(vec![]);
    let missing = r#"{"type":"load","id":2,"impl":"llm-llamacpp","device":"cpu","weights_dir":"/models/missing"}"#.to_string();
    let wrong = r#"{"type":"load","id":3,"impl":"other","device":"cpu","weights_dir":"/m"}"#.to_string();
    let nodir = r#"{"type":"load","id":4,"impl":"llm-llamacpp","device":"cpu"}"#.to_string();
    let out = run(&[hello(5), missing, wrong, nodir, SHUTDOWN.to_string()], dir.path(), b);
    let codes: Vec<_> = out.iter().filter_map(|m| if let Message::Error(e) = m { Some(e.code) } else { None }).collect();
    assert_eq!(codes, [ErrorCode::ModelMissing, ErrorCode::Unsupported, ErrorCode::InvalidInput]);
    for (f, code) in
        [(LoadError::Oom("x".into()), ErrorCode::Oom), (LoadError::Crash("x".into()), ErrorCode::Crash), (LoadError::Failed("x".into()), ErrorCode::ModelError)]
    {
        let (mut b, _) = backend(vec![]);
        b.fail_load = Some(match code {
            ErrorCode::Oom => || LoadError::Oom("x".into()),
            ErrorCode::Crash => || LoadError::Crash("x".into()),
            _ => || LoadError::Failed("x".into()),
        });
        let _ = f;
        let out = run(&[hello(5), LOAD.to_string(), SHUTDOWN.to_string()], dir.path(), b);
        let Message::Error(e) = &out[1] else { panic!() };
        assert_eq!(e.code, code);
    }
}

#[test]
fn bad_requests_are_refused_not_panics() {
    let dir = tempfile::tempdir().unwrap();
    let n = prepare(dir.path(), PROMPT);
    let (b, _) = backend(vec![]);
    let bad_params = [r#"{"max_tokens":0}"#, r#"{"max_tokens":"x"}"#, r#"{"temperature":9}"#, r#"{"thinking":1}"#, r#"{"timeout_s":0}"#];
    let mut lines = vec![hello(5), LOAD.to_string()];
    for (i, p) in bad_params.iter().enumerate() {
        lines.push(with_len(run_line(10 + i as u64, "j", p), n));
    }
    // Other prompt files: not JSON, wrong role, and a buffer that lies outside its segment.
    std::fs::write(dir.path().join("cfa4-ai-in2"), "not json").unwrap();
    lines.push(with_len(run_line(30, "j", "{}").replace("/cfa4-ai-in", "/cfa4-ai-in2"), 8));
    let wrong = r#"{"messages":[{"role":"tool","content":"x"}]}"#;
    std::fs::write(dir.path().join("cfa4-ai-in3"), wrong).unwrap();
    lines.push(with_len(run_line(31, "j", "{}").replace("/cfa4-ai-in", "/cfa4-ai-in3"), wrong.len()));
    lines.push(with_len(run_line(32, "j", "{}"), 1_000_000));
    let out = run(&lines, dir.path(), b);
    let errors: Vec<_> = out.iter().filter_map(|m| if let Message::Error(e) = m { Some(e.code) } else { None }).collect();
    assert_eq!(errors.len(), bad_params.len() + 3, "{out:?}");
    assert!(errors.iter().all(|c| *c == ErrorCode::InvalidInput), "{errors:?}");
}

#[test]
fn a_shared_memory_name_with_a_slash_is_a_protocol_error() {
    let dir = tempfile::tempdir().unwrap();
    let (b, _) = backend(vec![]);
    let line = with_len(run_line(3, "j", "{}").replace("/cfa4-ai-in", "/cfa4-ai-a/b"), 10);
    let mut out = Vec::new();
    let r = serve(Cursor::new([hello(5), LOAD.to_string(), line].join("\n") + "\n"), &mut out, b, dir.path());
    assert!(r.is_err());
    assert!(parse(out).iter().any(|m| matches!(m, Message::Error(e) if e.code == ErrorCode::Protocol)));
}

#[test]
fn run_before_load_is_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let n = prepare(dir.path(), PROMPT);
    let (b, _) = backend(vec![]);
    let out = run(&[hello(5), with_len(run_line(3, "j", "{}"), n), SHUTDOWN.to_string()], dir.path(), b);
    let Message::Error(e) = &out[1] else { panic!() };
    assert_eq!(e.code, ErrorCode::Unsupported);
}

#[test]
fn engine_failures_map_to_error_codes_and_the_model_is_dropped_on_crash() {
    let dir = tempfile::tempdir().unwrap();
    let n = prepare(dir.path(), PROMPT);
    let (b, _) = backend(vec![Err(GenError::Oom("mem".into())), Err(GenError::Model("bad".into())), Ok(vec![(true, "fine".into())])]);
    let lines = vec![hello(5), LOAD.to_string(), with_len(run_line(3, "a", "{}"), n), with_len(run_line(4, "b", "{}"), n), SHUTDOWN.to_string()];
    let out = run(&lines, dir.path(), b);
    let codes: Vec<_> = out.iter().filter_map(|m| if let Message::Error(e) = m { Some((e.reply_to, e.code)) } else { None }).collect();
    // After an out-of-memory the engine is gone: the next run says the model is not loaded.
    assert_eq!(codes, [(Some(3), ErrorCode::Oom), (Some(4), ErrorCode::Unsupported)]);
}

#[test]
fn model_error_keeps_the_engine_loaded() {
    let dir = tempfile::tempdir().unwrap();
    let n = prepare(dir.path(), PROMPT);
    let (b, _) = backend(vec![Err(GenError::Model("bad".into())), Ok(vec![(true, "fine".into())])]);
    let lines = vec![hello(5), LOAD.to_string(), with_len(run_line(3, "a", "{}"), n), with_len(run_line(4, "b", "{}"), n), SHUTDOWN.to_string()];
    let out = run(&lines, dir.path(), b);
    let Message::Error(e) = out.iter().find(|m| matches!(m, Message::Error(_))).unwrap() else { panic!() };
    assert_eq!(e.code, ErrorCode::ModelError);
    assert_eq!(output(dir.path(), out.iter().rev().find(|m| matches!(m, Message::Result(_))).unwrap())["text"], "fine");
}

#[test]
fn thinking_budget_exhausted_has_its_own_subcode() {
    let dir = tempfile::tempdir().unwrap();
    let n = prepare(dir.path(), PROMPT);
    let (mut b, _) = backend(vec![Ok(vec![(false, "still thinking".into())])]);
    b.finish = "length".into();
    let out = run(&[hello(5), LOAD.to_string(), with_len(run_line(3, "a", "{}"), n), SHUTDOWN.to_string()], dir.path(), b);
    let Message::Error(e) = out.iter().find(|m| matches!(m, Message::Error(_))).unwrap() else { panic!() };
    assert_eq!(e.code, ErrorCode::ModelError);
    assert_eq!(e.subcode.as_deref(), Some("reasoning_exhausted"));
}

#[test]
fn timeout_and_oversized_results_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    let n = prepare(dir.path(), PROMPT);
    let (b, _) = backend(vec![Err(GenError::Timeout)]);
    let out = run(&[hello(5), LOAD.to_string(), with_len(run_line(3, "a", "{}"), n), SHUTDOWN.to_string()], dir.path(), b);
    let Message::Error(e) = out.iter().find(|m| matches!(m, Message::Error(_))).unwrap() else { panic!() };
    assert_eq!(e.subcode.as_deref(), Some("timeout"));
    // The answer does not fit the 65 536-byte output buffer.
    let (b, _) = backend(vec![Ok(vec![(true, "a".repeat(70_000))])]);
    let out = run(&[hello(5), LOAD.to_string(), with_len(run_line(3, "a", "{}"), n), SHUTDOWN.to_string()], dir.path(), b);
    assert!(out.iter().any(|m| matches!(m, Message::Error(e) if e.code == ErrorCode::InvalidInput)));
}

fn live(b: Box<dyn Backend>, dir: &Path) -> (UnixStream, BufReader<UnixStream>, std::thread::JoinHandle<()>) {
    let (host, worker) = UnixStream::pair().unwrap();
    let (host_r, worker_w) = UnixStream::pair().unwrap();
    let dir = dir.to_path_buf();
    let t = std::thread::spawn(move || {
        let _ = serve(BufReader::new(worker), worker_w, b, &dir);
    });
    (host, BufReader::new(host_r), t)
}

fn next(r: &mut BufReader<UnixStream>) -> Message {
    let mut line = String::new();
    r.read_line(&mut line).unwrap();
    MessageReader::new(Cursor::new(line.into_bytes())).next_message().unwrap().expect("the worker closed the connection")
}

#[test]
fn cancel_stops_the_run_and_a_second_run_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let n = prepare(dir.path(), PROMPT);
    let (mut b, _) = backend(vec![]);
    b.wait_for_cancel = true;
    let (mut host, mut rd, t) = live(b, dir.path());
    for l in [hello(5), LOAD.to_string()] {
        writeln!(host, "{l}").unwrap();
    }
    assert_eq!(next(&mut rd).kind(), "caps");
    assert_eq!(next(&mut rd).kind(), "loaded");
    writeln!(host, "{}", with_len(run_line(3, "j1", "{}"), n)).unwrap();
    // A partial shows the run started streaming.
    loop {
        if matches!(next(&mut rd), Message::Partial(_)) {
            break;
        }
    }
    writeln!(host, "{}", with_len(run_line(4, "j2", "{}"), n)).unwrap();
    writeln!(host, r#"{{"type":"cancel","id":5,"job":"j1"}}"#).unwrap();
    let (mut refused, mut cancelled) = (false, false);
    while !cancelled {
        match next(&mut rd) {
            Message::Error(e) if e.reply_to == Some(4) => refused = e.code == ErrorCode::Unsupported,
            Message::Error(e) if e.reply_to == Some(3) => {
                assert_eq!(e.code, ErrorCode::Cancelled);
                cancelled = true;
            }
            _ => {}
        }
    }
    assert!(refused);
    writeln!(host, "{SHUTDOWN}").unwrap();
    t.join().unwrap();
}

#[test]
fn shutdown_during_a_run_ends_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let n = prepare(dir.path(), PROMPT);
    let (mut b, _) = backend(vec![]);
    b.wait_for_cancel = true;
    let (mut host, mut rd, t) = live(b, dir.path());
    for l in [hello(5), LOAD.to_string()] {
        writeln!(host, "{l}").unwrap();
    }
    next(&mut rd);
    next(&mut rd);
    writeln!(host, "{}", with_len(run_line(3, "j1", "{}"), n)).unwrap();
    loop {
        if matches!(next(&mut rd), Message::Partial(_)) {
            break;
        }
    }
    writeln!(host, "{SHUTDOWN}").unwrap();
    t.join().unwrap();
}

#[test]
fn garbage_on_the_wire_ends_the_session_with_a_protocol_error() {
    let dir = tempfile::tempdir().unwrap();
    let (b, _) = backend(vec![]);
    let mut out = Vec::new();
    let r = serve(Cursor::new(b"{not json\n".to_vec()), &mut out, b, dir.path());
    assert!(r.is_err());
    assert!(parse(out).iter().any(|m| matches!(m, Message::Error(e) if e.code == ErrorCode::Protocol)));
}
