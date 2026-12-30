//! The real engine supervisor against a fake `llama-server` (a Python script on a Unix socket).
//! The mode of the fake is the stem of the `.gguf` file name.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cfa4_ai_protocol::Device;
use cfa4_llm_worker::server::{LlamaServerBackend, LlamaServerConfig};
use cfa4_llm_worker::{Backend, Chunk, GenError, LoadError};
use serde_json::json;

const FAKE: &str = r#"#!/usr/bin/env python3
import os, socket, sys, json, time
args = sys.argv[1:]
sock_path = args[args.index("--host") + 1]
mode = os.path.basename(args[args.index("-m") + 1])[:-5]
key = os.environ.get("LLAMA_API_KEY", "")
assert "--no-webui" in args
assert args[args.index("--cache-ram") + 1] == "0"
assert os.environ.get("LLAMA_RESUME") == "0"
assert os.environ.get("OMP_WAIT_POLICY") == "PASSIVE"
if "--device" in args:
    assert args[args.index("--device") + 1] == "Vulkan0"
    assert "-ngl" not in args
    assert os.environ["GGML_VK_VISIBLE_DEVICES"].isdigit()
    if mode == "nogpu":
        sys.stderr.write("error: invalid device: Vulkan0\n"); sys.exit(1)
else:
    # the processor, or the user's CUDA build of the engine
    layers = args[args.index("-ngl") + 1]
    assert (layers, os.environ["CUDA_VISIBLE_DEVICES"]) in (("0", ""), ("999", "0"))
    assert "GGML_VK_VISIBLE_DEVICES" not in os.environ
if mode == "startcrash":
    sys.stderr.write("boom: unknown argument\n"); sys.exit(3)
if mode == "startoom":
    sys.stderr.write("ggml_backend_cuda_buffer_type_alloc_buffer: cudaMalloc failed: out of memory\n"); sys.exit(1)
if mode == "never":
    time.sleep(60)
srv = socket.socket(socket.AF_UNIX); srv.bind(sock_path); srv.listen(4)
def sse(c, d):
    b = ("data: " + json.dumps(d) + "\n\n").encode()
    c.sendall(("%x\r\n" % len(b)).encode() + b + b"\r\n")
def handle(c):
    data = b""
    while b"\r\n\r\n" not in data:
        data += c.recv(65536)
    head, _, rest = data.partition(b"\r\n\r\n")
    lines = head.decode().split("\r\n")
    method, path, _ = lines[0].split(" ")
    hdr = {l.split(":", 1)[0].lower(): l.split(":", 1)[1].strip() for l in lines[1:]}
    if hdr.get("authorization") != "Bearer " + key:
        c.sendall(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"); c.close(); return
    if path == "/health":
        body = b'{"status":"ok"}'
        c.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: close\r\n\r\n" % len(body) + body); c.close(); return
    n = int(hdr.get("content-length", "0"))
    while len(rest) < n:
        rest += c.recv(65536)
    req = json.loads(rest)
    assert req["stream"] is True
    if mode == "error500":
        body = json.dumps({"error": {"message": "context too small"}}).encode()
        c.sendall(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: %d\r\nConnection: close\r\n\r\n" % len(body) + body); c.close(); return
    if mode == "oom500":
        body = json.dumps({"error": {"message": "failed to allocate buffer"}}).encode()
        c.sendall(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: %d\r\nConnection: close\r\n\r\n" % len(body) + body); c.close(); return
    if mode == "hugeline":
        c.sendall(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n" + b"data: " + b"x" * (3 * 1024 * 1024)); c.close(); return
    c.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
    if mode == "dieonrun":
        sse(c, {"choices": [{"delta": {"content": "par"}}]})
        sys.stderr.write("terminate called after throwing an instance of 'std::bad_alloc'\n"); sys.stderr.flush()
        os._exit(134)
    if mode == "slow":
        for i in range(2000):
            sse(c, {"choices": [{"delta": {"content": "t"}}]}); time.sleep(0.01)
    sse(c, {"choices": [{"delta": {"reasoning_content": "hm"}}]})
    sse(c, {"choices": [{"delta": {"content": "Hel"}}]})
    sse(c, {"choices": [{"delta": {"content": "lo"}, "finish_reason": "stop"}]})
    sse(c, {"choices": [], "usage": {"prompt_tokens": 5, "completion_tokens": 3}})
    b = b"data: [DONE]\n\n"
    c.sendall(("%x\r\n" % len(b)).encode() + b + b"\r\n0\r\n\r\n")
    c.close()
while True:
    c, _ = srv.accept()
    try:
        handle(c)
    except (BrokenPipeError, ConnectionResetError):
        pass
"#;

struct Env {
    _tmp: tempfile::TempDir,
    runtime: PathBuf,
    binary: PathBuf,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let binary = tmp.path().join("fake-llama-server");
    std::fs::write(&binary, FAKE).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let runtime = tmp.path().join("run");
    std::fs::create_dir(&runtime).unwrap();
    Env { _tmp: tmp, runtime, binary }
}

fn backend(e: &Env, load_timeout: Duration) -> LlamaServerBackend {
    LlamaServerBackend::new(LlamaServerConfig {
        binary: e.binary.clone(),
        launcher: None,
        gpu_binary: None,
        vulkan_visible: None,
        runtime_dir: e.runtime.clone(),
        threads: 2,
        context: 512,
        load_timeout,
    })
}

fn model_dir(e: &Env, mode: &str) -> PathBuf {
    let d = e._tmp.path().join(format!("m-{mode}"));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(format!("{mode}.gguf")), b"GGUF").unwrap();
    d
}

/// Loads on GPU 0 with `gpu_binary` (the same fake engine).
fn load_gpu(e: &Env, mode: &str, gpu_binary: Option<PathBuf>, visible: Option<&str>) -> Result<(), LoadError> {
    let mut b = backend(e, Duration::from_secs(20));
    b.config.gpu_binary = gpu_binary;
    b.config.vulkan_visible = visible.map(String::from);
    let mut r = b.load(&model_dir(e, mode), Device::Gpu(0), &|| false);
    for _ in 0..40 {
        match &r {
            Err(LoadError::Failed(m)) if m.contains("Text file busy") => {
                std::thread::sleep(Duration::from_millis(50));
                r = b.load(&model_dir(e, mode), Device::Gpu(0), &|| false);
            }
            _ => break,
        }
    }
    r.map(drop)
}

#[test]
fn a_gpu_load_uses_the_gpu_engine_and_never_falls_back() {
    let e = env();
    let gpu = Some(e.binary.clone());
    load_gpu(&e, "ok", gpu.clone(), None).unwrap();
    load_gpu(&e, "ok", gpu.clone(), Some("1")).unwrap();
    // the card does not take the model, or the host allows no card: an error, not a run on the processor
    assert!(load_gpu(&e, "nogpu", gpu.clone(), None).is_err());
    assert!(matches!(load_gpu(&e, "ok", gpu, Some("")), Err(LoadError::Unsupported(_))));
    // without a Vulkan engine the card goes to the CUDA path
    load_gpu(&e, "ok", None, None).unwrap();
}

fn load(e: &Env, mode: &str) -> Result<Box<dyn cfa4_llm_worker::Model>, LoadError> {
    // A freshly written mock engine script can lose the ETXTBSY race ("Text file busy") against a parallel fork;
    // only that spawn error is retried (at most 40 x 50 ms).
    let mut r = backend(e, Duration::from_secs(20)).load(&model_dir(e, mode), Device::Cpu, &|| false);
    for _ in 0..40 {
        match &r {
            Err(LoadError::Failed(m)) if m.contains("Text file busy") => {
                std::thread::sleep(Duration::from_millis(50));
                r = backend(e, Duration::from_secs(20)).load(&model_dir(e, mode), Device::Cpu, &|| false);
            }
            _ => break,
        }
    }
    r
}

fn collect(m: &mut dyn cfa4_llm_worker::Model, secs: u64) -> (Result<cfa4_llm_worker::Finish, GenError>, String, String) {
    let (mut a, mut r) = (String::new(), String::new());
    let res = m.generate(&json!({"messages":[{"role":"user","content":"hi"}],"stream":true}), Instant::now() + Duration::from_secs(secs), &mut |c| {
        match c {
            Chunk::Answer(t) => a.push_str(t),
            Chunk::Reasoning(t) => r.push_str(t),
            Chunk::Tick => {}
        }
        true
    });
    (res, a, r)
}

fn leftovers(e: &Env) -> usize {
    std::fs::read_dir(&e.runtime).unwrap().count()
}

#[test]
fn streams_answer_and_reasoning_with_the_api_key() {
    let e = env();
    let mut m = load(&e, "ok").unwrap();
    let (res, a, r) = collect(m.as_mut(), 20);
    let f = res.unwrap();
    assert_eq!((a.as_str(), r.as_str(), f.reason.as_str()), ("Hello", "hm", "stop"));
    assert_eq!((f.prompt_tokens, f.completion_tokens), (Some(5), Some(3)));
    // A second job on the same engine works.
    assert!(collect(m.as_mut(), 20).0.is_ok());
    assert!(m.rss_mb().is_some());
    drop(m);
    assert_eq!(leftovers(&e), 0, "the socket directory is removed with the engine");
}

#[test]
fn startup_failures_are_classified_and_leave_nothing_behind() {
    let e = env();
    assert!(matches!(load(&e, "startcrash"), Err(LoadError::Crash(m)) if m.contains("boom")));
    assert!(matches!(load(&e, "startoom"), Err(LoadError::Oom(_))));
    assert_eq!(leftovers(&e), 0);
}

#[test]
fn a_missing_or_ambiguous_model_folder_is_refused() {
    let e = env();
    let empty = e._tmp.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let b = backend(&e, Duration::from_secs(5));
    assert!(matches!(b.load(&empty, Device::Cpu, &|| false), Err(LoadError::Missing(_))));
    assert!(matches!(b.load(&e._tmp.path().join("nope"), Device::Cpu, &|| false), Err(LoadError::Missing(_))));
    std::fs::write(empty.join("a.gguf"), b"x").unwrap();
    std::fs::write(empty.join("b.gguf"), b"x").unwrap();
    assert!(matches!(b.load(&empty, Device::Cpu, &|| false), Err(LoadError::Invalid(_))));
    assert!(matches!(b.load(Path::new("relative"), Device::Cpu, &|| false), Err(LoadError::Invalid(_))));
    assert_eq!(leftovers(&e), 0);
}

#[test]
fn a_relative_or_missing_binary_is_unsupported() {
    let e = env();
    let mut b = backend(&e, Duration::from_secs(5));
    b.config.binary = PathBuf::from("llama-server");
    assert!(matches!(b.load(&model_dir(&e, "ok"), Device::Cpu, &|| false), Err(LoadError::Unsupported(_))));
}

#[test]
fn loading_stops_on_abort_and_on_timeout() {
    let e = env();
    let t = Instant::now();
    let r = backend(&e, Duration::from_secs(30)).load(&model_dir(&e, "never"), Device::Cpu, &|| t.elapsed() > Duration::from_millis(500));
    assert!(matches!(r, Err(LoadError::Aborted)));
    let r = backend(&e, Duration::from_secs(1)).load(&model_dir(&e, "never"), Device::Cpu, &|| false);
    assert!(matches!(r, Err(LoadError::Failed(m)) if m.contains("not ready")));
    assert_eq!(leftovers(&e), 0);
}

#[test]
fn http_errors_map_to_model_error_and_oom() {
    let e = env();
    let mut m = load(&e, "error500").unwrap();
    assert!(matches!(collect(m.as_mut(), 20).0, Err(GenError::Model(msg)) if msg.contains("context too small")));
    let mut m = load(&e, "oom500").unwrap();
    assert!(matches!(collect(m.as_mut(), 20).0, Err(GenError::Oom(_))));
}

#[test]
fn an_engine_that_dies_mid_stream_is_oom_or_crash_not_a_hang() {
    let e = env();
    let mut m = load(&e, "dieonrun").unwrap();
    let (res, a, _) = collect(m.as_mut(), 20);
    assert_eq!(a, "par");
    assert!(matches!(res, Err(GenError::Oom(_))), "{res:?}");
}

#[test]
fn a_hostile_oversized_line_is_refused() {
    let e = env();
    let mut m = load(&e, "hugeline").unwrap();
    let res = collect(m.as_mut(), 20).0;
    assert!(matches!(res, Err(GenError::Crash(_) | GenError::Model(_))), "{res:?}");
}

#[test]
fn cancel_and_deadline_stop_a_slow_generation() {
    let e = env();
    let mut m = load(&e, "slow").unwrap();
    let mut n = 0;
    let res = m.generate(&json!({"messages":[{"role":"user","content":"hi"}],"stream":true}), Instant::now() + Duration::from_secs(30), &mut |c| {
        if matches!(c, Chunk::Answer(_)) {
            n += 1;
        }
        n < 5
    });
    assert!(matches!(res, Err(GenError::Cancelled)), "{res:?}");
    let started = Instant::now();
    let res = m.generate(&json!({"messages":[{"role":"user","content":"hi"}],"stream":true}), Instant::now() + Duration::from_millis(300), &mut |_| true);
    assert!(matches!(res, Err(GenError::Timeout)), "{res:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_file_that_is_not_gguf_is_refused_before_the_engine_reads_it() {
    let e = env();
    let d = model_dir(&e, "bad");
    std::fs::write(d.join("bad.gguf"), b"this is not a model").unwrap();
    let r = backend(&e, Duration::from_secs(20)).load(&d, Device::Cpu, &|| false);
    assert!(matches!(r.map(drop), Err(LoadError::Invalid(m)) if m.contains("not a GGUF file")));
}
