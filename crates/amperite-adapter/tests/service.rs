//! The adapter against a fake `basalt` (no GPU, no model): loopback only, private key, startup and
//! request timeouts, cancel, crash, orderly SIGTERM stop.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use cfa4_ai_runtime_api::*;
use cfa4_amperite_adapter::{Amperite, AmperiteConfig, AmperiteError, AmperiteRuntime};
use cfa4_runtime_supervisor::SupervisorError;
use serde_json::json;
use tokio_util::sync::CancellationToken;

static SERIAL: Mutex<()> = Mutex::new(());

const FAKE: &str = r#"#!/usr/bin/python3
import json, os, signal, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
if sys.argv[1] == '--version':
    print('v0.10.0'); sys.exit(0)
args = dict(zip(sys.argv[2::2], sys.argv[3::2]))
assert sys.argv[1] == 'serve' and args['--host'] == '127.0.0.1'
key = open(args['--api-key-file']).readline().strip()
mode = open(args['--model']).read().strip()
if mode.startswith('fail:'):
    print('[server] ready on 127.0.0.1', flush=True)
    time.sleep(0.5)
    print('[server] error: ' + mode[5:], file=sys.stderr, flush=True)
    sys.exit(2)
open(os.path.join(os.environ['HOME'], 'argv'), 'w').write(' '.join(sys.argv) + '\n' + os.environ['CUDA_VISIBLE_DEVICES'])
def stop(*_):
    open(os.path.join(os.environ['HOME'], 'stopped'), 'w').write('term')
    os._exit(0)
signal.signal(signal.SIGTERM, stop)
polls = 0
class H(BaseHTTPRequestHandler):
    def reply(self, code, value):
        body = json.dumps(value).encode()
        self.send_response(code)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        if self.path == '/health':
            # like the real service: 200 while the model still loads
            global polls
            polls += 1
            loading = mode == 'never-loaded' or polls < 3
            return self.reply(503 if mode == 'never-healthy' else 200, {'loaded': not loading, 'loading': loading, 'key_sent': 'Authorization' in self.headers})
        if self.headers.get('Authorization') != 'Bearer ' + key:
            return self.reply(401, {})
        self.reply(200, {'object': 'list', 'data': [{'id': 'm'}]})
    def do_POST(self):
        if self.headers.get('Authorization') != 'Bearer ' + key or self.headers['Content-Type'] != 'application/json':
            return self.reply(401, {})
        body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        if self.path == '/v1/chat/completions':
            return self.chat(body)
        if self.path == '/v1/slow':
            time.sleep(30)
        if self.path == '/v1/crash':
            os._exit(3)
        self.reply(200, body)
    def chat(self, body):
        assert body['reasoning_effort'] == 'none'
        prompt = body['messages'][0]['content']
        if not body['stream']:
            if prompt == 'die':
                os._exit(3)
            if prompt == 'think':
                return self.reply(200, {'choices': [{'message': {'content': '', 'reasoning_content': 'hm'}, 'finish_reason': 'length'}]})
            return self.reply(200, {'choices': [{'message': {'content': 'hello'}, 'finish_reason': 'stop'}], 'usage': {'prompt_tokens': 3, 'completion_tokens': 1}})
        # as the real service: no length, the body ends with the connection
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        def event(v):
            self.wfile.write(('data: ' + json.dumps(v) + '\n\n').encode())
            self.wfile.flush()
        try:
            self.wfile.write(b': keep-alive\n\n')
            event({'choices': [{'delta': {'role': 'assistant', 'content': ''}}]})
            event({'choices': [{'delta': {'reasoning_content': 'hm'}}]})
            if prompt == 'think':
                event({'choices': [{'delta': {}, 'finish_reason': 'length'}]})
                self.wfile.write(b'data: [DONE]\n\n')
                return
            event({'choices': [{'delta': {'content': 'hel'}}]})
            while prompt == 'endless':
                time.sleep(0.02)
                event({'choices': [{'delta': {'content': 'x'}}]})
            if prompt == 'cut':
                return
            event({'choices': [{'delta': {'content': 'lo'}}]})
            event({'choices': [{'delta': {}, 'finish_reason': 'length'}]})
            event({'choices': [], 'usage': {'prompt_tokens': 3, 'completion_tokens': 2}})
            self.wfile.write(b'data: [DONE]\n\n')
        except OSError:
            open(os.path.join(os.environ['HOME'], 'aborted'), 'w').write('y')
    def log_message(self, *a):
        pass
server = ThreadingHTTPServer(('127.0.0.1', int(args['--port'])), H)
if mode == 'silent':
    time.sleep(30)
print('[server] ready    http://127.0.0.1:%s/v1  openai+anthropic api-key=on' % args['--port'])
server.serve_forever()
"#;

fn setup(name: &str, mode: &str) -> (PathBuf, AmperiteConfig) {
    let root = std::env::temp_dir().join(format!("cfa4-amperite-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let executable = root.join("basalt");
    fs::write(&executable, FAKE).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    let model = root.join("model.basalt");
    fs::write(&model, mode).unwrap();
    let config = AmperiteConfig {
        executable,
        allowed_versions: vec!["v0.10.0".into()],
        model,
        data_dir: root.join("data"),
        gpu_ids: vec!["GPU-0000".into()],
        startup_timeout: Duration::from_secs(10),
        shutdown_timeout: Duration::from_secs(5),
    };
    (root, config)
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

const LONG: Duration = Duration::from_secs(10);

#[test]
fn starts_on_loopback_with_a_private_key_and_stops_on_sigterm() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (root, config) = setup("ok", "ok");
    let no = AtomicBool::new(false);
    let mut service = Amperite::start(&config, &no).unwrap();
    let key_path = config.data_dir.join("api-key");
    assert_eq!(fs::metadata(&key_path).unwrap().permissions().mode() & 0o777, 0o600);
    let key = read(&key_path).trim().to_owned();
    assert_eq!(key.len(), 64);
    let argv = read(&config.data_dir.join("argv"));
    assert!(argv.contains("--host 127.0.0.1") && argv.ends_with("GPU-0000") && !argv.contains(&key), "{argv}");
    assert_eq!(service.health(LONG, &no).unwrap()["key_sent"], false);
    assert_eq!(service.models(LONG, &no).unwrap()["data"][0]["id"], "m");
    assert_eq!(service.post("/v1/load", &json!({"model": "m"}), LONG, &no).unwrap()["model"], "m");
    assert!(service.stop(), "the service ends by itself on SIGTERM");
    assert_eq!(read(&config.data_dir.join("stopped")), "term");
    assert!(!key_path.exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_slow_request_times_out_or_is_cancelled() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (root, config) = setup("slow", "ok");
    let no = AtomicBool::new(false);
    let mut service = Amperite::start(&config, &no).unwrap();
    assert!(matches!(service.post("/v1/slow", &json!({}), Duration::from_millis(300), &no), Err(AmperiteError::Timeout)));
    let cancel = Arc::new(AtomicBool::new(false));
    let setter = Arc::clone(&cancel);
    let handle = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        setter.store(true, Ordering::SeqCst);
    });
    let begun = Instant::now();
    assert!(matches!(service.post("/v1/slow", &json!({}), LONG, &cancel), Err(AmperiteError::Cancelled)));
    assert!(begun.elapsed() < Duration::from_secs(5));
    handle.join().unwrap();
    assert!(service.stop());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_crash_is_reported_as_one() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (root, config) = setup("crash", "ok");
    let no = AtomicBool::new(false);
    let mut service = Amperite::start(&config, &no).unwrap();
    assert!(matches!(service.post("/v1/crash", &json!({}), LONG, &no), Err(AmperiteError::Exited(_))));
    assert!(matches!(service.health(LONG, &no), Err(AmperiteError::Exited(_))));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_start_that_never_gets_ready_ends_and_leaves_no_key() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for mode in ["silent", "never-healthy", "never-loaded"] {
        let (root, mut config) = setup(mode, mode);
        config.startup_timeout = Duration::from_millis(1500);
        let error = Amperite::start(&config, &AtomicBool::new(false)).err().unwrap();
        assert!(matches!(error, AmperiteError::Supervisor(SupervisorError::StartupTimeout | SupervisorError::HealthTimeout(_))), "{mode}: {error}");
        assert!(!config.data_dir.join("api-key").exists());
        let _ = fs::remove_dir_all(root);
    }
}

#[test]
fn cancel_and_a_missing_gpu_start_nothing() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (root, mut config) = setup("none", "ok");
    assert!(matches!(Amperite::start(&config, &AtomicBool::new(true)), Err(AmperiteError::Cancelled)));
    config.gpu_ids.clear();
    assert!(Amperite::start(&config, &AtomicBool::new(false)).is_err());
    assert!(!config.data_dir.exists());
    let _ = fs::remove_dir_all(root);
}

/// One model file, ready to load.
struct Registry(ModelManifest);

#[async_trait]
impl ModelRegistry for Registry {
    async fn register_local(&self, m: ModelManifest) -> Result<ModelId, RuntimeError> {
        Ok(m.id)
    }
    async fn inspect(&self, _: &ModelId) -> Result<ModelStatus, RuntimeError> {
        Ok(ModelStatus { manifest: self.0.clone(), state: ModelState::Ready, estimate: None, resident_devices: Vec::new(), last_error: None })
    }
    async fn assess(&self, _: &ModelId, _: Option<DeviceId>) -> Result<ResourceEstimate, RuntimeError> {
        Err(RuntimeError::RuntimeUnavailable)
    }
    async fn list(&self) -> Result<Vec<ModelStatus>, RuntimeError> {
        Ok(Vec::new())
    }
    async fn unregister(&self, _: &ModelId) -> Result<(), RuntimeError> {
        Ok(())
    }
}

fn runtime(name: &str, mode: &str) -> (PathBuf, AmperiteRuntime) {
    let (root, config) = setup(name, mode);
    let manifest = ModelManifest {
        id: "m".into(),
        display_name: "m".into(),
        local_path: config.model.clone(),
        format: "basalt".into(),
        file_size_bytes: 1,
        sha256: None,
        source_uri: None,
        model_license: None,
        accepted_license: true,
        user_installed: true,
        runtime_compatibility: Vec::new(),
        task_capabilities: Vec::new(),
    };
    (root, AmperiteRuntime::new(config, "test".into(), Arc::new(Registry(manifest))))
}

fn runtime_config() -> RuntimeConfig {
    RuntimeConfig {
        enabled: true,
        allowed_backends: vec![BackendKind::Cuda],
        default_device: None,
        max_parallel_jobs: 1,
        max_resident_models: 1,
        memory_reserve_percent: 10,
        allow_cpu_fallback: false,
        local_only: true,
        startup_timeout: LONG,
        shutdown_timeout: LONG,
    }
}

fn request(job: &str, prompt: &str) -> InferenceRequest {
    InferenceRequest {
        job_id: job.into(),
        model_id: "m".into(),
        task: InferenceTask::ChatCompletion,
        input: InferenceInput::Text { prompt: prompt.into() },
        options: InferenceOptions {
            max_output_tokens: Some(8),
            temperature: None,
            top_p: None,
            seed: None,
            stop_sequences: Vec::new(),
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Interactive,
        deadline_ms: None,
        trace_id: "t".into(),
    }
}

fn run<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(future)
}

#[test]
fn the_runtime_loads_answers_streams_and_unloads() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (root, runtime) = runtime("rt", "ok");
    run(async {
        let id: ModelId = "m".into();
        let no = CancellationToken::new;
        assert!(matches!(runtime.load_model(&id, None, no()).await, Err(RuntimeError::RuntimeUnavailable)));
        runtime.start(runtime_config()).await.unwrap();
        assert!(matches!(runtime.submit(request("j", "hi"), no()).await, Err(RuntimeError::InvalidRequest(_))));
        assert_eq!(runtime.load_model(&id, None, no()).await.unwrap().state, ModelState::Resident);
        assert!(runtime.load_model(&id, None, no()).await.is_err());

        let reply = runtime.submit(request("j", "hi"), no()).await.unwrap();
        assert!(matches!(&reply.output, InferenceOutput::Text { content } if content == "hello"));
        assert_eq!(reply.usage.unwrap().output_tokens, Some(1));

        let stream = runtime.submit_stream(request("s", "hi"), no()).await.unwrap();
        let all = collect_stream("s".into(), stream, 1024).await.unwrap();
        assert!(matches!(&all.output, InferenceOutput::Text { content } if content == "hello"));
        assert_eq!((all.finish_reason, all.usage.unwrap().output_tokens), (FinishReason::LengthLimit, Some(2)));

        let stream = runtime.submit_stream(request("cut", "cut"), no()).await.unwrap();
        assert!(collect_stream("cut".into(), stream, 1024).await.is_err());

        // a model that cannot switch thinking off must not answer with an empty success
        assert!(matches!(runtime.submit(request("t", "think"), no()).await, Err(RuntimeError::AdapterIncompatible(_))));
        let stream = runtime.submit_stream(request("ts", "think"), no()).await.unwrap();
        assert!(collect_stream("ts".into(), stream, 1024).await.is_err());

        // the consumer does not read: the full channel must not block the cancel
        let stream = runtime.submit_stream(request("e", "endless"), no()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2500)).await;
        runtime.cancel_job(&"e".into()).await.unwrap();
        assert!(matches!(collect_stream("e".into(), stream, 1 << 20).await, Err(RuntimeError::Cancelled)));
        assert!(runtime.cancel_job(&"e".into()).await.is_err());
        assert_eq!(runtime.health().await.unwrap().resident_models, 1);
        // the connection was closed, which is what stops the real generation
        tokio::time::sleep(Duration::from_millis(300)).await;

        runtime.unload_model(&id).await.unwrap();
        assert_eq!(runtime.health().await.unwrap().resident_models, 0);
        runtime.load_model(&id, None, no()).await.unwrap();
        assert!(matches!(runtime.submit(request("d", "die"), no()).await, Err(RuntimeError::EngineCrashed(_))));
        assert!(matches!(runtime.health().await.unwrap().state, RuntimeState::Failed { .. }));
        runtime.shutdown().await.unwrap();
    });
    assert_eq!(read(&root.join("data/aborted")), "y");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_load_can_be_cancelled() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (root, runtime) = runtime("rt-cancel", "never-loaded");
    run(async {
        runtime.start(runtime_config()).await.unwrap();
        let cancel = CancellationToken::new();
        let setter = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            setter.cancel();
        });
        let begun = Instant::now();
        assert!(matches!(runtime.load_model(&"m".into(), None, cancel).await, Err(RuntimeError::Cancelled)));
        assert!(begun.elapsed() < Duration::from_secs(8));
        assert_eq!(runtime.health().await.unwrap().resident_models, 0);
    });
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_failed_load_says_why() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    for (said, kind) in [
        ("--model: architecture is 'x', no model adapter is registered for it", "incompatible"),
        ("x did not load: no VRAM is left for the expert cache", "resources"),
        ("something new", "startup"),
    ] {
        let (root, runtime) = runtime(&format!("rt-{kind}"), &format!("fail:{said}"));
        run(async {
            runtime.start(runtime_config()).await.unwrap();
            let e = runtime.load_model(&"m".into(), None, CancellationToken::new()).await.unwrap_err();
            let text = match (&e, kind) {
                (RuntimeError::ModelIncompatible(t), "incompatible")
                | (RuntimeError::ResourceRejected(t), "resources")
                | (RuntimeError::StartupFailed(t), "startup") => t,
                _ => panic!("{kind}: {e:?}"),
            };
            assert!(text.contains(said), "{text}");
            assert_eq!(runtime.health().await.unwrap().resident_models, 0);
        });
        let _ = fs::remove_dir_all(root);
    }
}
