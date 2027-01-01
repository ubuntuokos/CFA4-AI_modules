//! Against a fake local server on a real loopback port: the whole path engine client → host
//! socket → server, and the confined host binary.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cfa4_ai_runtime_api::*;
use cfa4_provider::{Address, Declaration, Endpoint, EndpointClass, EndpointSet, LocalAddress, Loopback};
use cfa4_provider_host::*;
use tokio_util::sync::CancellationToken;

/// What the fake server does with a chat request.
#[derive(Clone, Copy, PartialEq)]
enum Chat {
    Answer,
    Redirect,
    Truncated,
    Hang,
}

struct Fake {
    port: u16,
    /// Request lines and bodies seen.
    seen: Arc<Mutex<Vec<String>>>,
    chats: Arc<AtomicUsize>,
    dropped: Arc<AtomicBool>,
}

fn respond(mut s: TcpStream, status: &str, extra: &str, body: &str) {
    let _ = write!(s, "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

fn fake(chat: Chat) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let fake = Fake { port, seen: Arc::default(), chats: Arc::default(), dropped: Arc::default() };
    let (seen, chats, dropped) = (fake.seen.clone(), fake.chats.clone(), fake.dropped.clone());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let (seen, chats, dropped) = (seen.clone(), chats.clone(), dropped.clone());
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let (mut first, mut length) = (String::new(), 0usize);
                reader.read_line(&mut first).expect("request line");
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).expect("header");
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some(n) = header.strip_prefix("Content-Length: ") {
                        length = n.trim().parse().expect("length");
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).expect("body");
                let body = String::from_utf8(body).expect("utf-8");
                seen.lock().expect("lock").push(format!("{}{body}", first));
                if first.starts_with("GET /v1/models") {
                    let list = r#"{"data":[{"id":"small","max_model_len":4096},{"id":"big:120b-cloud"},{"id":"alias"}]}"#;
                    respond(stream, "200 OK", "", list);
                } else if first.starts_with("GET /api/tags") {
                    respond(stream, "200 OK", "", r#"{"models":[{"name":"alias:latest","remote_host":"https://ollama.com"},{"name":"small:latest"}]}"#);
                } else if first.starts_with("POST /v1/chat/completions") {
                    chats.fetch_add(1, Ordering::SeqCst);
                    let streamed = body.contains("\"stream\":true");
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                    let piece = "data: {\"choices\":[{\"delta\":{\"content\":\"Szia\"}}]}\n\n";
                    let end = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":1}}\n\ndata: [DONE]\n\n";
                    match chat {
                        Chat::Redirect => respond(stream, "302 Found", "Location: http://example.com/\r\n", ""),
                        Chat::Answer if streamed => {
                            let _ = write!(stream, "{head}{piece}{end}");
                        }
                        Chat::Answer => respond(stream, "200 OK", "", r#"{"choices":[{"message":{"content":"Szia"},"finish_reason":"length"}]}"#),
                        Chat::Truncated => {
                            let _ = write!(stream, "{head}{piece}");
                        }
                        Chat::Hang => {
                            let _ = write!(stream, "{head}{piece}");
                            let mut byte = [0];
                            // returns when the host closes its side
                            let _ = reader.read(&mut byte);
                            dropped.store(true, Ordering::SeqCst);
                        }
                    }
                } else {
                    respond(stream, "404 Not Found", "", "");
                }
            });
        }
    });
    fake
}

fn private_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cfa4-ph-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir).expect("dir");
    dir
}

fn config(port: u16) -> HostConfig {
    let mut endpoints = EndpointSet::default();
    for (id, declaration) in [("local", Declaration::LocalServer), ("proxy", Declaration::Undeclared)] {
        let address = Address::Local(LocalAddress { host: Loopback::V4, port });
        endpoints.add(Endpoint { id: id.into(), display_name: id.into(), address, declaration, needs_key: false }).expect("endpoint");
    }
    HostConfig { endpoints, ..HostConfig::default() }
}

/// The host served in a thread (not confined: the sandbox applies to a whole process).
fn host(name: &str, port: u16) -> ProviderHost {
    let socket = private_dir(name).join(SOCKET_NAME);
    let listener = UnixListener::bind(&socket).expect("socket");
    let config = config(port);
    thread::spawn(move || serve(&listener, config));
    ProviderHost::new(socket)
}

fn config_of_runtime() -> RuntimeConfig {
    RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cpu],
        default_device: None,
        max_parallel_jobs: 2,
        max_resident_models: 1,
        memory_reserve_percent: 10,
        allow_cpu_fallback: false,
        local_only: true,
        startup_timeout: Duration::from_secs(5),
        shutdown_timeout: Duration::from_secs(5),
    }
}

fn request(job: &str, model: &str) -> InferenceRequest {
    InferenceRequest {
        job_id: job.into(),
        model_id: model.into(),
        task: InferenceTask::ChatCompletion,
        input: InferenceInput::Chat { messages: vec![ChatMessage { role: "user".into(), content: "titkos szöveg".into() }] },
        options: InferenceOptions {
            max_output_tokens: Some(16),
            temperature: None,
            top_p: None,
            seed: None,
            stop_sequences: Vec::new(),
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Balanced,
        deadline_ms: Some(20_000),
        trace_id: "t".into(),
    }
}

async fn ready(host: &ProviderHost, endpoint: &str) -> ProviderRuntime {
    let runtime = ProviderRuntime::new(host.clone(), endpoint);
    runtime.start(config_of_runtime()).await.expect("start");
    runtime
}

#[tokio::test(flavor = "multi_thread")]
async fn a_declared_local_server_answers_and_streams() {
    let server = fake(Chat::Answer);
    let host = host("answer", server.port);
    let runtime = ready(&host, "local").await;
    runtime.load_model(&"small".into(), None, CancellationToken::new()).await.expect("load");

    let response = runtime.submit(request("a", "small"), CancellationToken::new()).await.expect("submit");
    assert_eq!(response.output, InferenceOutput::Text { content: "Szia".into() });
    assert_eq!(response.finish_reason, FinishReason::LengthLimit);

    let stream = runtime.submit_stream(request("b", "small"), CancellationToken::new()).await.expect("stream");
    let response = collect_stream("b".into(), stream, 1024).await.expect("collect");
    assert_eq!(response.output, InferenceOutput::Text { content: "Szia".into() });
    assert_eq!(response.usage.expect("usage").input_tokens, Some(3));
    assert_eq!(runtime.health().await.expect("health").active_jobs, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_sent_to_a_gateway_or_a_cloud_model() {
    let server = fake(Chat::Answer);
    let host = host("policy", server.port);
    let models = host.models("local").expect("models");
    let class = |id: &str| models.iter().find(|m| m.id == id).expect("model").class;
    assert_eq!(class("small"), EndpointClass::LocalServer);
    assert_eq!(class("big:120b-cloud"), EndpointClass::External);
    assert_eq!(class("alias"), EndpointClass::External, "the server's own remote mark counts");

    for (endpoint, model) in [("proxy", "small"), ("local", "big:120b-cloud"), ("local", "alias")] {
        let chat = ChatRequest {
            endpoint: endpoint.into(),
            model: model.into(),
            messages: vec![ChatMessage { role: "user".into(), content: "titkos szöveg".into() }],
            max_tokens: None,
            temperature: None,
            top_p: None,
            seed: None,
            stop: Vec::new(),
            stream: true,
            timeout_ms: None,
            project: None,
            origins: Vec::new(),
        };
        let error = host.chat(chat, &|| Ok(()), &mut |_| true).expect_err("refused");
        assert!(matches!(error, RuntimeError::SecurityRejected(_)), "{endpoint} {model}: {error}");
        let runtime = ready(&host, endpoint).await;
        assert!(runtime.load_model(&model.into(), None, CancellationToken::new()).await.is_err());
    }
    assert_eq!(server.chats.load(Ordering::SeqCst), 0);
    assert!(!server.seen.lock().expect("lock").iter().any(|r| r.contains("titkos")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_redirect_and_a_cut_stream_are_failures_and_are_not_retried() {
    for (name, mode) in [("redirect", Chat::Redirect), ("cut", Chat::Truncated)] {
        let server = fake(mode);
        let host = host(name, server.port);
        let runtime = ready(&host, "local").await;
        runtime.load_model(&"small".into(), None, CancellationToken::new()).await.expect("load");
        let stream = runtime.submit_stream(request("a", "small"), CancellationToken::new()).await.expect("stream");
        assert!(matches!(collect_stream("a".into(), stream, 1024).await, Err(RuntimeError::EngineCrashed(_))), "{name}");
        assert_eq!(server.chats.load(Ordering::SeqCst), 1, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_closes_the_connection_to_the_server() {
    let server = fake(Chat::Hang);
    let host = host("cancel", server.port);
    let runtime = ready(&host, "local").await;
    runtime.load_model(&"small".into(), None, CancellationToken::new()).await.expect("load");
    let mut stream = runtime.submit_stream(request("a", "small"), CancellationToken::new()).await.expect("stream");
    assert!(matches!(stream.recv().await, Some(Ok(InferenceChunk::Text { .. }))));
    runtime.cancel_job(&"a".into()).await.expect("cancel");
    assert_eq!(stream.recv().await, Some(Err(RuntimeError::Cancelled)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !server.dropped.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "the host kept the connection");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_bad_request_or_a_dead_server_does_not_stop_the_host() {
    let dead = TcpListener::bind("127.0.0.1:0").expect("bind").local_addr().expect("addr").port();
    let host = host("dead", dead);
    assert_eq!(host.health("local").expect("health"), Health::Unreachable);
    assert!(host.models("local").is_err());
    assert!(host.health("nobody").is_err());
    let socket = std::env::temp_dir().join(format!("cfa4-ph-{}-dead", std::process::id())).join(SOCKET_NAME);
    for junk in [&b"not json\n"[..], &b"{\"op\":\"run\"}\n"[..], &[0xff; 100]] {
        let mut s = std::os::unix::net::UnixStream::connect(&socket).expect("connect");
        s.write_all(junk).expect("write");
    }
    assert_eq!(host.endpoints().expect("still serving").len(), 2);
}

#[test]
fn the_confined_host_starts_and_reaches_its_server() {
    let support = cfa4_sandbox::probe();
    let server = fake(Chat::Answer);
    let config = config(server.port);
    let profile = host_profile(&config, "/nonexistent".into(), None);
    if !cfa4_sandbox::missing(&profile, &support).is_empty() {
        eprintln!("SKIP: {:?}", cfa4_sandbox::missing(&profile, &support));
        return;
    }
    let dir = private_dir("confined");
    let process = HostProcess::spawn(env!("CARGO_BIN_EXE_cfa4-provider-host").as_ref(), &config, &dir).expect("spawn");
    let host = ProviderHost::new(process.socket());
    assert_eq!(host.health("local").expect("health"), Health::Reachable);
    assert_eq!(host.models("local").expect("models").len(), 3);
}
