//! The adapter against a mock ComfyUI on the loopback interface: the whole message flow, and
//! hostile or broken answers.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use cfa4_ai_protocol::{
    Buffer, BufferKind, Cancel, Device, ErrorCode, Hello, Load, Message, MessageReader, PixelFormat, Run, Shutdown, Tier, Unload, VersionRange, write_message,
};
use cfa4_comfy_adapter::comfy::Comfy;
use cfa4_comfy_adapter::{Dirs, WORKFLOW_IMPL, node_impl, serve};
use serde_json::{Value, json};

const TOKEN: &str = "test-token";

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Ok,
    OutOfMemory,
    NodeError,
    Refuse,
    Garbage,
    Huge,
    Escape,
    NoHistory,
    Hang,
    Drop,
    WsGarbage,
}

struct Mock {
    mode: Mode,
    output: PathBuf,
    input: PathBuf,
    /// Every `POST` as (path, body).
    posts: Mutex<Vec<(String, Value)>>,
    /// Names seen in the input directory when the prompt arrived.
    staged: Mutex<Vec<String>>,
    events: Mutex<Option<Sender<Value>>>,
}

fn request(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>, String)> {
    let mut data = Vec::new();
    let mut byte = [0u8; 1];
    while !data.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).ok()?;
        data.push(byte[0]);
    }
    let head = String::from_utf8(data).ok()?;
    let mut first = head.split_whitespace();
    let (method, path) = (first.next()?.to_owned(), first.next()?.to_owned());
    let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse::<usize>().ok()).unwrap_or(0);
    let mut body = vec![0; length];
    stream.read_exact(&mut body).ok()?;
    Some((method, path, body, head))
}

fn reply(stream: &mut TcpStream, status: u16, body: &[u8]) {
    let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body));
}

fn websocket(stream: TcpStream, mock: &Mock) {
    let Ok(mut socket) = tungstenite::accept(stream) else { return };
    let (tx, rx): (Sender<Value>, Receiver<Value>) = channel();
    *mock.events.lock().unwrap() = Some(tx);
    // The channel closes when the next socket replaces the sender.
    while let Ok(event) = rx.recv() {
        let message = match &event {
            Value::String(s) if s == "close" => break,
            Value::String(s) => tungstenite::Message::text(s.clone()),
            v => tungstenite::Message::text(v.to_string()),
        };
        if socket.send(message).is_err() {
            break;
        }
    }
}

fn prompt(mock: &Mock, body: &Value) -> (u16, Vec<u8>) {
    if mock.mode == Mode::Refuse {
        return (400, json!({"error": {"type": "prompt_outputs_failed_validation"}}).to_string().into_bytes());
    }
    let mut names: Vec<String> =
        fs::read_dir(&mock.input).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    names.sort();
    *mock.staged.lock().unwrap() = names;
    let events = mock.events.lock().unwrap().clone().expect("the socket is opened before the prompt");
    let event = |kind: &str, data: Value| events.send(json!({"type": kind, "data": data})).unwrap();
    assert!(body.get("client_id").is_some());
    match mock.mode {
        Mode::Drop => events.send(json!("close")).unwrap(),
        Mode::Hang => {}
        Mode::OutOfMemory => {
            event("execution_error", json!({"prompt_id": "p-1", "exception_type": "torch.OutOfMemoryError", "exception_message": "Allocation on device"}))
        }
        Mode::NodeError => event("execution_error", json!({"prompt_id": "p-1", "exception_type": "ValueError", "exception_message": "bad tensor"})),
        _ => {
            if mock.mode == Mode::WsGarbage {
                for junk in ["{", "[]", "null", r#"{"type":5,"data":"x"}"#] {
                    events.send(json!(junk)).unwrap();
                }
                event("progress", json!({"prompt_id": "p-1", "value": -1, "max": 0}));
                event("progress", json!({"prompt_id": "p-1", "value": 1e300, "max": 1e300}));
            }
            event("progress", json!({"prompt_id": "other", "value": 1, "max": 9}));
            event("progress", json!({"prompt_id": "p-1", "value": 2, "max": 4, "node": "3"}));
            event("execution_success", json!({"prompt_id": "p-1"}));
        }
    }
    (200, json!({"prompt_id": "p-1", "number": 1}).to_string().into_bytes())
}

fn handle(mut stream: TcpStream, mock: &Mock) {
    let mut peek = [0u8; 7];
    while matches!(stream.peek(&mut peek), Ok(n) if n < 7) {
        thread::sleep(Duration::from_millis(1));
    }
    if &peek == b"GET /ws" {
        return websocket(stream, mock);
    }
    let Some((method, path, body, head)) = request(&mut stream) else { return };
    if !head.to_ascii_lowercase().contains(&format!("authorization: bearer {TOKEN}")) {
        return reply(&mut stream, 401, b"");
    }
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if method == "POST" {
        mock.posts.lock().unwrap().push((path.clone(), body.clone()));
    }
    let (status, answer) = match (method.as_str(), path.as_str()) {
        ("GET", "/object_info") if mock.mode == Mode::Garbage => (200, b"<html>".to_vec()),
        ("GET", "/object_info") if mock.mode == Mode::Huge => (200, vec![b' '; 33 * 1024 * 1024]),
        ("GET", "/object_info") => {
            (200, json!({"KSampler": {"input": {"optional": {"model": [["here.ckpt"]]}}}, "Save Image (x)": {}, "save image x": {}}).to_string().into_bytes())
        }
        ("GET", "/system_stats") => (200, b"{}".to_vec()),
        ("POST", "/prompt") => prompt(mock, &body),
        ("GET", "/history/p-1") if mock.mode == Mode::NoHistory => (200, b"{}".to_vec()),
        ("GET", "/history/p-1") => {
            fs::create_dir_all(mock.output.join("sub")).unwrap();
            fs::write(mock.output.join("sub/a.png"), b"png").unwrap();
            let (name, sub) = if mock.mode == Mode::Escape { ("passwd", "../../etc") } else { ("a.png", "sub") };
            let outputs = json!({
                "9": {"images": [{"filename": name, "subfolder": sub, "type": "output"}, {"filename": "t.png", "subfolder": "", "type": "temp"}]},
                "10": {"text": ["hello"]},
            });
            (200, json!({"p-1": {"outputs": outputs, "status": {"status_str": "success"}}}).to_string().into_bytes())
        }
        ("POST", "/queue" | "/interrupt" | "/free") => (200, Vec::new()),
        _ => (404, Vec::new()),
    };
    reply(&mut stream, status, &answer);
}

struct Host {
    reader: MessageReader<BufReader<UnixStream>>,
    writer: UnixStream,
    mock: Arc<Mock>,
    dir: tempfile::TempDir,
    worker: thread::JoinHandle<()>,
}

impl Host {
    fn start(mode: Mode) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs { input: dir.path().join("input"), output: dir.path().join("output"), shm: dir.path().to_owned() };
        fs::write(dir.path().join("cfa4-ai-info"), vec![0u8; 4096]).unwrap();
        let mock = Arc::new(Mock {
            mode,
            input: dirs.input.clone(),
            output: dirs.output.clone(),
            posts: Mutex::new(Vec::new()),
            staged: Mutex::new(Vec::new()),
            events: Mutex::new(None),
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = Arc::clone(&mock);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mock = Arc::clone(&served);
                thread::spawn(move || handle(stream, &mock));
            }
        });
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let worker = thread::spawn(move || {
            let reader = BufReader::new(theirs.try_clone().unwrap());
            serve(reader, theirs, Comfy::new(port, TOKEN), dirs).unwrap();
        });
        let reader = MessageReader::new(BufReader::new(ours.try_clone().unwrap()));
        Self { reader, writer: ours, mock, dir, worker }
    }

    fn send(&mut self, m: Message) {
        write_message(&mut self.writer, &m).unwrap();
    }

    fn next(&mut self) -> Message {
        self.reader.next_message().unwrap().expect("the worker closed the connection")
    }

    fn ask(&mut self, m: Message) -> Message {
        self.send(m);
        self.next()
    }

    fn hello(&mut self) -> Message {
        self.ask(Message::Hello(Hello { id: 1, protocol: VersionRange { min: 1, max: 5 }, host: "test".into() }))
    }

    fn load(&mut self) {
        assert!(matches!(self.hello(), Message::Caps(_)));
        let load = Load { id: 2, implementation: WORKFLOW_IMPL.into(), device: Device::Gpu(0), precision: None, weights_dir: None };
        assert!(matches!(self.ask(Message::Load(load)), Message::Loaded(_)));
    }

    fn run_message(&self, files: Value) -> Message {
        let info = Buffer {
            shm: "/cfa4-ai-info".into(),
            offset: 0,
            len: 4096,
            kind: BufferKind::Json,
            width: None,
            height: None,
            stride: None,
            frames: None,
            format: Some(PixelFormat::Utf8Json),
            color: None,
            premultiplied: None,
        };
        let mut params = serde_json::Map::new();
        params.insert("workflow".into(), json!({"3": {"class_type": "KSampler", "inputs": {}}}));
        params.insert("files".into(), files);
        Message::Run(Run {
            id: 3,
            job: "job-1".into(),
            implementation: WORKFLOW_IMPL.into(),
            device: Device::Gpu(0),
            inputs: BTreeMap::new(),
            outputs: BTreeMap::from([("info".to_owned(), info)]),
            params,
            tier: Tier::Standard,
            seed: None,
            range: None,
            chunk: None,
            sequence: None,
        })
    }

    /// Runs and returns the final answer and the progress seen before it.
    fn run(&mut self, files: Value) -> (Message, Vec<(u64, u64, Option<String>)>) {
        let m = self.run_message(files);
        self.send(m);
        let mut progress = Vec::new();
        loop {
            match self.next() {
                Message::Progress(p) => progress.push((p.done, p.total, p.stage)),
                other => return (other, progress),
            }
        }
    }

    fn posted(&self, path: &str) -> bool {
        self.mock.posts.lock().unwrap().iter().any(|(p, _)| p == path)
    }

    fn stop(mut self) {
        self.send(Message::Shutdown(Shutdown { id: 99 }));
        self.worker.join().unwrap();
    }
}

fn code(m: Message) -> ErrorCode {
    match m {
        Message::Error(e) => e.code,
        other => panic!("expected an error, got {other:?}"),
    }
}

#[test]
fn node_classes_become_capability_ids() {
    assert_eq!(node_impl("KSampler"), "comfy-ksampler");
    assert_eq!(node_impl("Save Image (x)"), "comfy-save-image-x-");
    assert_eq!(node_impl(&"é".repeat(200)), "comfy-");
    assert_eq!(node_impl(&"a".repeat(200)).len(), 64);
}

#[test]
fn whole_flow_with_files_progress_and_result() {
    let mut host = Host::start(Mode::Ok);
    let Message::Caps(caps) = host.hello() else { panic!("no caps") };
    assert_eq!(caps.impls, [WORKFLOW_IMPL, "comfy-ksampler", "comfy-save-image-x", "comfy-save-image-x-"]);
    host.load();
    let source = host.dir.path().join("source.png");
    fs::write(&source, b"input").unwrap();
    let (answer, progress) = host.run(json!({"in.png": source}));
    assert_eq!(progress, [(2, 4, Some("KSampler".to_owned()))]);
    let Message::Result(result) = answer else { panic!("{answer:?}") };
    let len = usize::try_from(result.outputs["info"].len).unwrap();
    let info: Value = serde_json::from_slice(&fs::read(host.dir.path().join("cfa4-ai-info")).unwrap()[..len]).unwrap();
    assert_eq!(info, json!({"files": [host.mock.output.join("sub/a.png")]}));
    // The input was there for the run and is gone after it.
    assert_eq!(*host.mock.staged.lock().unwrap(), ["in.png"]);
    assert!(!host.mock.input.join("in.png").exists());
    assert!(source.exists());
    assert!(
        matches!(host.ask(Message::Unload(Unload { id: 4, implementation: WORKFLOW_IMPL.into(), device: Some(Device::Gpu(0)) })), Message::Stats(s) if s.loaded.is_empty())
    );
    assert!(host.posted("/free"));
    host.stop();
}

#[test]
fn cancel_interrupts_the_prompt() {
    let mut host = Host::start(Mode::Hang);
    host.load();
    let m = host.run_message(json!({}));
    host.send(m);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(code(host.ask(Message::Cancel(Cancel { id: 4, job: "job-1".into() }))), ErrorCode::Cancelled);
    assert!(host.posted("/queue") && host.posted("/interrupt"));
    host.stop();
}

#[test]
fn failures_map_to_protocol_codes() {
    for (mode, expected) in [
        (Mode::OutOfMemory, ErrorCode::Oom),
        (Mode::NodeError, ErrorCode::ModelError),
        (Mode::Refuse, ErrorCode::InvalidInput),
        (Mode::Drop, ErrorCode::Crash),
        (Mode::Escape, ErrorCode::ModelError),
        (Mode::NoHistory, ErrorCode::ModelError),
    ] {
        let mut host = Host::start(mode);
        host.load();
        assert_eq!(code(host.run(json!({})).0), expected);
        host.stop();
    }
}

#[test]
fn hostile_answers_do_not_end_the_worker() {
    for mode in [Mode::Garbage, Mode::Huge] {
        let mut host = Host::start(mode);
        assert_eq!(code(host.hello()), ErrorCode::Crash);
        assert_eq!(code(host.hello()), ErrorCode::Crash);
        host.stop();
    }
    let mut host = Host::start(Mode::WsGarbage);
    host.load();
    let (answer, progress) = host.run(json!({}));
    assert!(matches!(answer, Message::Result(_)), "{answer:?}");
    assert_eq!(progress.len(), 1);
    host.stop();
}

#[test]
fn bad_requests_are_refused_and_nothing_is_overwritten() {
    let mut host = Host::start(Mode::Ok);
    host.load();
    let source = host.dir.path().join("source.png");
    fs::write(&source, b"input").unwrap();
    fs::create_dir_all(&host.mock.input).unwrap();
    fs::write(host.mock.input.join("taken.png"), b"old").unwrap();
    for files in [
        json!({"../x": source}),
        json!({".hidden": source}),
        json!({"a.png": "relative"}),
        json!({"a.png": "/nonexistent"}),
        json!({"taken.png": source}),
        json!([1]),
    ] {
        assert_eq!(code(host.run(files).0), ErrorCode::InvalidInput);
    }
    assert_eq!(fs::read(host.mock.input.join("taken.png")).unwrap(), b"old");
    assert!(!host.posted("/prompt"));
    host.stop();
}

#[test]
fn a_workflow_that_cannot_run_is_never_queued() {
    let mut host = Host::start(Mode::Ok);
    host.load();
    for (workflow, expected) in [
        (json!({"1": {"class_type": "NoSuchNode", "inputs": {}}}), ErrorCode::InvalidInput),
        (json!({"1": {"class_type": "KSampler", "inputs": {"model": "gone.ckpt"}}}), ErrorCode::ModelMissing),
    ] {
        let Message::Run(mut run) = host.run_message(json!({})) else { panic!("not a run") };
        run.params.insert("workflow".into(), workflow);
        assert_eq!(code(host.ask(Message::Run(run))), expected);
    }
    assert!(!host.posted("/prompt"));
    host.stop();
}
