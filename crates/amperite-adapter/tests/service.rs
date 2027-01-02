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

use cfa4_amperite_adapter::{Amperite, AmperiteConfig, AmperiteError};
use cfa4_runtime_supervisor::SupervisorError;
use serde_json::json;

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
        if self.path == '/v1/slow':
            time.sleep(30)
        if self.path == '/v1/crash':
            os._exit(3)
        self.reply(200, body)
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
