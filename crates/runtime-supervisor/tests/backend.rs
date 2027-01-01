//! Generic backend supervisor tests (F4): declarative launch, version
//! allowlist, provider-owned ready protocol, bounded logs, health checks,
//! resource sampling, orderly stop and bounded crash restarts.

use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use cfa4_runtime_supervisor::SupervisorError;
use cfa4_runtime_supervisor::backend::{
    ArgValue, BackendArgument, BackendLaunch, BackendSpec, BackendSupervisor, HealthProbe, HealthState, LogStream, MAX_LOG_LINE_CHARS, MAX_LOG_LINES,
    ReadyFormat, RestartPolicy, TcpHealthProbe,
};

static SERIAL: Mutex<()> = Mutex::new(());

fn dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("cfa4-backend-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn fake_body(version: &str, pre_ready: &str, after_ready: &str) -> String {
    format!(
        r#"
if [ "$1" = "--version" ]; then
  printf '%s\n' '{version}'
  exit 0
fi
PORT=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--port" ]; then PORT="$a"; fi
  prev="$a"
done
if [ -n "${{FAKE_RECORD:-}}" ]; then
  {{
    printf 'HOME=%s\n' "$HOME"
    printf 'LD_LIBRARY_PATH=%s\n' "$LD_LIBRARY_PATH"
    printf 'TMPDIR=%s\n' "$TMPDIR"
    printf 'CUDA_VISIBLE_DEVICES=%s\n' "${{CUDA_VISIBLE_DEVICES-}}"
    printf 'FAKE_SETTING=%s\n' "$FAKE_SETTING"
    printf 'ARGS:'
    for a in "$@"; do printf '%s|' "$a"; done
    printf '\n'
  }} > "$FAKE_RECORD"
fi
{pre_ready}
printf 'boot line\n'
printf 'stderr boot\n' >&2
printf 'FAKE_READY {{"pid":%s,"origin":"http://127.0.0.1:%s"}}\n' "$$" "$PORT"
{after_ready}
"#
    )
}

const WAIT_FOR_STOP: &str = r#"
while IFS= read -r line; do
  if [ "$line" = "STOP" ]; then exit 0; fi
done
exit 0
"#;

fn spec(exe: &Path, prefix: &str, format: ReadyFormat) -> BackendSpec {
    BackendSpec {
        provider_id: "fake-backend".into(),
        executable: exe.to_path_buf(),
        allowed_versions: vec!["fake-backend 1.2.3".into()],
        subcommand: None,
        stop_with_sigterm: false,
        version_args: vec!["--version".into()],
        arguments: vec![
            BackendArgument { flag: "--config".into(), value: Some(ArgValue::ConfigPath) },
            BackendArgument { flag: "--host".into(), value: Some(ArgValue::LoopbackHost) },
            BackendArgument { flag: "--port".into(), value: Some(ArgValue::Port) },
            BackendArgument { flag: "--model".into(), value: Some(ArgValue::ModelPath) },
            BackendArgument { flag: "--api-key-file".into(), value: Some(ArgValue::ApiKeyFile) },
            BackendArgument { flag: "--data".into(), value: Some(ArgValue::DataDir) },
            BackendArgument { flag: "--label".into(), value: Some(ArgValue::Literal("a;b $(touch nope)".into())) },
        ],
        ready_prefix: prefix.into(),
        ready_format: format,
        environment: BTreeMap::from([("FAKE_SETTING".into(), "value-1".into())]),
        gpu_env_var: Some("CUDA_VISIBLE_DEVICES".into()),
        shutdown_command: Some("STOP".into()),
        startup_timeout: Duration::from_secs(3),
        shutdown_timeout: Duration::from_millis(800),
        declared_build_id: Some("build-abc".into()),
    }
}

fn launch_for(root: &Path, gpu_ids: Vec<&str>) -> BackendLaunch {
    let config = root.join("config.json");
    let model = root.join("model.basalt");
    let api_key = root.join("api-key");
    fs::write(&config, b"{\"model\":\"m\"}").unwrap();
    fs::write(&model, b"model bytes").unwrap();
    fs::write(&api_key, b"secret-token").unwrap();
    fs::set_permissions(&api_key, fs::Permissions::from_mode(0o600)).unwrap();
    BackendLaunch {
        data_dir: root.join("data"),
        config_path: Some(config),
        model_path: Some(model),
        api_key_file: Some(api_key),
        gpu_ids: gpu_ids.into_iter().map(str::to_string).collect(),
    }
}

fn wait_for<F: Fn() -> bool>(timeout: Duration, condition: F) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn json_ready() -> ReadyFormat {
    ReadyFormat::Json { require_pid: true, require_origin: true }
}

#[test]
fn starts_with_own_ready_protocol_identity_environment_and_orderly_stop() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = dir("start");
    let exe = write_script(&root, "fake-backend", &fake_body("fake-backend 1.2.3", "", WAIT_FOR_STOP));
    let record = root.join("record.txt");
    let mut config = spec(&exe, "FAKE_READY ", json_ready());
    config.environment.insert("FAKE_RECORD".into(), record.to_string_lossy().into_owned());
    let launch = launch_for(&root, vec!["GPU-aaaa", "GPU-bbbb"]);
    let data_dir = launch.data_dir.clone();
    let config_path = launch.config_path.clone().unwrap();
    let supervisor = BackendSupervisor::new(config, launch, RestartPolicy { max_restarts: 0, base_delay: Duration::ZERO }).unwrap();

    let mut backend = supervisor.start().unwrap();
    assert!(backend.ready_line().starts_with("FAKE_READY "));
    let ready_json = backend.ready_json().unwrap();
    assert_eq!(ready_json.get("pid").and_then(serde_json::Value::as_u64), Some(u64::from(backend.pid())));
    let identity = backend.identity();
    assert_eq!(identity.provider_id, "fake-backend");
    assert_eq!(identity.observed_version, "fake-backend 1.2.3");
    assert_eq!(identity.declared_build_id.as_deref(), Some("build-abc"));
    assert_eq!(identity.config_sha256.as_ref().map(String::len), Some(64));
    assert_eq!(identity.arguments.first().map(String::as_str), Some("--config"));
    assert!(identity.arguments.iter().any(|arg| arg == "127.0.0.1"));
    assert!(identity.arguments.iter().any(|arg| arg == "a;b $(touch nope)"));
    assert!(identity.arguments.iter().any(|arg| arg == &data_dir.to_string_lossy()));

    let recorded = fs::read_to_string(&record).unwrap();
    assert!(recorded.contains(&format!("HOME={}", data_dir.display())), "{recorded}");
    assert!(recorded.contains("LD_LIBRARY_PATH=\n"), "clean env: {recorded}");
    assert!(recorded.contains(&format!("TMPDIR={}\n", data_dir.join("tmp").display())), "{recorded}");
    assert!(recorded.contains("CUDA_VISIBLE_DEVICES=GPU-aaaa,GPU-bbbb\n"), "{recorded}");
    assert!(recorded.contains("FAKE_SETTING=value-1\n"), "{recorded}");
    assert!(recorded.contains(&format!("ARGS:--config|{}|--host|127.0.0.1|--port|", config_path.display())), "{recorded}");
    assert!(recorded.contains("|--model|"), "{recorded}");
    assert!(recorded.contains("|--api-key-file|"), "{recorded}");
    assert!(recorded.contains("|--label|a;b $(touch nope)|\n"), "literal passed as one argv entry: {recorded}");
    assert!(!data_dir.join("nope").exists());
    assert!(!root.join("nope").exists());

    assert!(wait_for(Duration::from_secs(1), || {
        let logs = backend.logs();
        logs.iter().any(|line| line.stream == LogStream::Stdout && line.text == "boot line")
            && logs.iter().any(|line| line.stream == LogStream::Stderr && line.text == "stderr boot")
    }));
    let resources = backend.sample_resources();
    assert!(resources.is_some(), "process resource sample is available");
    let resources = resources.unwrap();
    assert!(resources.rss_bytes.unwrap_or(0) > 0);
    assert!(resources.threads.unwrap_or(0) >= 1);
    assert_eq!(backend.health().unwrap(), HealthState::Healthy);

    assert!(backend.shutdown());
    assert!(matches!(backend.health().unwrap(), HealthState::Exited(_)));
    assert!(backend.shutdown(), "second shutdown is idempotent");
}

#[test]
fn plain_line_ready_format_is_accepted_without_json() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = dir("line-ready");
    let body = r#"
if [ "$1" = "--version" ]; then printf '%s\n' 'fake-backend 1.2.3'; exit 0; fi
printf 'starting\n'
printf 'PROVIDER_READY\n'
while IFS= read -r line; do :; done
exit 0
"#;
    let exe = write_script(&root, "fake-backend", body);
    let mut config = spec(&exe, "PROVIDER_READY", ReadyFormat::Line);
    config.arguments.clear();
    config.shutdown_command = None;
    let launch = BackendLaunch { data_dir: root.join("data"), config_path: None, model_path: None, api_key_file: None, gpu_ids: Vec::new() };
    let supervisor = BackendSupervisor::new(config, launch, RestartPolicy { max_restarts: 0, base_delay: Duration::ZERO }).unwrap();
    let mut backend = supervisor.start().unwrap();
    assert_eq!(backend.ready_line(), "PROVIDER_READY");
    assert!(backend.ready_json().is_none());
    assert!(backend.shutdown());
}

#[test]
fn version_allowlist_bad_ready_early_exit_and_startup_timeout_are_typed_errors() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = dir("errors");

    let wrong_version = write_script(&root, "wrong-version", "if [ \"$1\" = \"--version\" ]; then echo 'fake-backend 9.9.9'; exit 0; fi\nexit 0");

    // Version rejection: construct launcher with a valid launch directory.
    let version_root = root.join("version");
    fs::create_dir_all(&version_root).unwrap();
    let mut config = spec(&wrong_version, "FAKE_READY ", json_ready());
    config.arguments.clear();
    let launch = BackendLaunch { data_dir: version_root.join("data"), config_path: None, model_path: None, api_key_file: None, gpu_ids: Vec::new() };
    let supervisor = BackendSupervisor::new(config, launch, RestartPolicy { max_restarts: 0, base_delay: Duration::ZERO }).unwrap();
    assert!(matches!(supervisor.start(), Err(SupervisorError::VersionRejected(_))));
    assert!(matches!(supervisor.start(), Err(SupervisorError::AlreadyStarted)));

    // Bad ready pid/origin, early exit and startup timeout.
    let bad_pid = write_script(
        &root,
        "bad-pid",
        r#"
if [ "$1" = "--version" ]; then printf '%s\n' 'fake-backend 1.2.3'; exit 0; fi
printf 'FAKE_READY {"pid":999999,"origin":"http://127.0.0.1:1"}\n'
while IFS= read -r line; do :; done
"#,
    );
    let mut config = spec(&bad_pid, "FAKE_READY ", json_ready());
    config.arguments.clear();
    let supervisor = BackendSupervisor::new(
        config,
        BackendLaunch { data_dir: root.join("badpid-data"), config_path: None, model_path: None, api_key_file: None, gpu_ids: Vec::new() },
        RestartPolicy { max_restarts: 0, base_delay: Duration::ZERO },
    )
    .unwrap();
    assert!(matches!(supervisor.start(), Err(SupervisorError::BadReadyRecord(_))));

    let early_exit = write_script(&root, "early", "if [ \"$1\" = \"--version\" ]; then echo 'fake-backend 1.2.3'; exit 0; fi\nexit 4");
    let mut config = spec(&early_exit, "FAKE_READY ", json_ready());
    config.arguments.clear();
    let supervisor = BackendSupervisor::new(
        config,
        BackendLaunch { data_dir: root.join("early-data"), config_path: None, model_path: None, api_key_file: None, gpu_ids: Vec::new() },
        RestartPolicy { max_restarts: 0, base_delay: Duration::ZERO },
    )
    .unwrap();
    assert!(matches!(supervisor.start(), Err(SupervisorError::ExitedEarly(_))));

    let silent =
        write_script(&root, "silent", "if [ \"$1\" = \"--version\" ]; then echo 'fake-backend 1.2.3'; exit 0; fi\nwhile IFS= read -r line; do :; done");
    let mut config = spec(&silent, "FAKE_READY ", json_ready());
    config.arguments.clear();
    config.startup_timeout = Duration::from_millis(150);
    let supervisor = BackendSupervisor::new(
        config,
        BackendLaunch { data_dir: root.join("silent-data"), config_path: None, model_path: None, api_key_file: None, gpu_ids: Vec::new() },
        RestartPolicy { max_restarts: 0, base_delay: Duration::ZERO },
    )
    .unwrap();
    assert!(matches!(supervisor.start(), Err(SupervisorError::StartupTimeout)));
}

#[test]
fn magnitude_ready_prefix_is_not_our_protocol_and_logs_are_bounded() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = dir("protocol-logs");
    let pre = r#"
i=0
while [ "$i" -lt 2500 ]; do
  printf 'flood line %s\n' "$i"
  i=$((i+1))
done
i=0
while [ "$i" -lt 600 ]; do printf 'xxxxxxxxxx'; i=$((i+1)); done
printf '\n'
printf 'MAGNITUDE_ICN_READY {"type":"icn_ready","protocolVersion":1,"origin":"http://127.0.0.1:1","instanceId":"x","pid":1,"apiVersion":2,"nativeBuild":"b"}\n'
"#;
    let body = fake_body("fake-backend 1.2.3", pre, WAIT_FOR_STOP).replace("FAKE_READY", "BASALT_READY");
    let exe = write_script(&root, "fake-backend", &body);
    let mut config = spec(&exe, "BASALT_READY ", json_ready());
    config.arguments.clear();
    config.arguments.push(BackendArgument { flag: "--port".into(), value: Some(ArgValue::Port) });
    let supervisor = BackendSupervisor::new(
        config,
        BackendLaunch { data_dir: root.join("data"), config_path: None, model_path: None, api_key_file: None, gpu_ids: Vec::new() },
        RestartPolicy { max_restarts: 0, base_delay: Duration::ZERO },
    )
    .unwrap();
    let mut backend = supervisor.start().unwrap();
    assert!(backend.ready_line().starts_with("BASALT_READY "));
    assert!(backend.ready_json().unwrap().get("origin").is_some());
    assert!(wait_for(Duration::from_secs(2), || backend.logs().len() == MAX_LOG_LINES));
    let logs = backend.logs();
    assert_eq!(logs.len(), MAX_LOG_LINES);
    assert!(logs.iter().any(|line| line.text.starts_with("MAGNITUDE_ICN_READY ")), "foreign prefix is only a log line");
    assert!(logs.iter().any(|line| line.truncated && line.text.chars().count() <= MAX_LOG_LINE_CHARS));
    assert!(logs.iter().all(|line| line.text.chars().count() <= MAX_LOG_LINE_CHARS));
    assert!(wait_for(Duration::from_secs(1), || backend.logs().iter().any(|line| line.stream == LogStream::Stderr && line.text == "stderr boot")));
    assert!(backend.shutdown());
}

#[test]
fn health_probes_and_crash_restarts_are_bounded() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = dir("health-crash");

    // A live child passes a loopback TCP probe and times out against a closed port.
    let long = write_script(&root, "long", &fake_body("fake-backend 1.2.3", "", WAIT_FOR_STOP));
    let mut config = spec(&long, "FAKE_READY ", json_ready());
    config.arguments.clear();
    config.arguments.push(BackendArgument { flag: "--port".into(), value: Some(ArgValue::Port) });
    let supervisor = BackendSupervisor::new(
        config,
        BackendLaunch { data_dir: root.join("live"), config_path: None, model_path: None, api_key_file: None, gpu_ids: Vec::new() },
        RestartPolicy::default(),
    )
    .unwrap();
    let mut backend = supervisor.start().unwrap();
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let addr = listener.local_addr().unwrap();
    let probe = TcpHealthProbe::new(addr).unwrap();
    backend.wait_healthy(&probe, Duration::from_secs(1)).unwrap();
    drop(listener);
    assert!(matches!(backend.wait_healthy(&probe, Duration::from_millis(100)), Err(SupervisorError::HealthTimeout(_))));
    assert!(matches!(TcpHealthProbe::new("192.0.2.1:80".parse().unwrap()), Err(SupervisorError::Config(_))));
    assert!(matches!(backend.wait_healthy(&probe, Duration::ZERO), Err(SupervisorError::Config(_))));
    assert!(backend.shutdown());

    // A crashing child is observed as Exited; restarts consume budget and stop.
    let crash = write_script(&root, "crash", &fake_body("fake-backend 1.2.3", "", "exit 7"));
    let mut config = spec(&crash, "FAKE_READY ", json_ready());
    config.arguments.clear();
    config.arguments.push(BackendArgument { flag: "--port".into(), value: Some(ArgValue::Port) });
    let supervisor = BackendSupervisor::new(
        config,
        BackendLaunch { data_dir: root.join("crash-data"), config_path: None, model_path: None, api_key_file: None, gpu_ids: Vec::new() },
        RestartPolicy { max_restarts: 1, base_delay: Duration::ZERO },
    )
    .unwrap();
    let mut first = supervisor.start().unwrap();
    let status = first.wait_for_exit(Duration::from_secs(2)).unwrap();
    assert!(status.is_some(), "child exited");
    assert!(matches!(first.health().unwrap(), HealthState::Exited(_)));
    let closed = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let closed_port = closed.local_addr().unwrap().port();
    drop(closed);
    let dead_probe = TcpHealthProbe::new(SocketAddr::from((Ipv4Addr::LOCALHOST, closed_port))).unwrap();
    assert!(matches!(first.wait_healthy(&dead_probe, Duration::from_millis(50)), Err(SupervisorError::ExitedBeforeHealth(_))));

    let mut second = supervisor.restart(Some(first)).unwrap();
    assert!(second.wait_for_exit(Duration::from_secs(2)).unwrap().is_some());
    assert_eq!(supervisor.restarts_used(), 1);
    assert!(matches!(supervisor.restart(Some(second)), Err(SupervisorError::RestartBudgetExhausted)));
    assert_eq!(supervisor.restarts_used(), 1);
    assert!(matches!(supervisor.start(), Err(SupervisorError::AlreadyStarted)));

    // start_with_retries also stays inside the budget.
    let never = write_script(&root, "never", "if [ \"$1\" = \"--version\" ]; then echo 'fake-backend 1.2.3'; exit 0; fi\nexit 3");
    let mut config = spec(&never, "FAKE_READY ", json_ready());
    config.arguments.clear();
    let supervisor = BackendSupervisor::new(
        config,
        BackendLaunch { data_dir: root.join("never-data"), config_path: None, model_path: None, api_key_file: None, gpu_ids: Vec::new() },
        RestartPolicy { max_restarts: 2, base_delay: Duration::ZERO },
    )
    .unwrap();
    assert!(matches!(supervisor.start_with_retries(), Err(SupervisorError::ExitedEarly(_))));
    assert_eq!(supervisor.restarts_used(), 2);
}

struct AlwaysHealthy;
impl HealthProbe for AlwaysHealthy {
    fn check(&self, _pid: u32) -> Result<bool, String> {
        Ok(true)
    }
}

#[test]
fn declarative_schema_and_hostile_inputs_are_refused() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = dir("validation");
    let exe = write_script(&root, "fake-backend", &fake_body("fake-backend 1.2.3", "", WAIT_FOR_STOP));
    let launch_dir = root.join("valid");
    fs::create_dir_all(&launch_dir).unwrap();
    let valid_launch = launch_for(&launch_dir, Vec::new());

    // Relative executable, bad flag, control character, empty allowlist.
    let mut relative = spec(Path::new("bin/fake"), "FAKE_READY ", json_ready());
    relative.arguments.clear();
    assert!(matches!(BackendSupervisor::new(relative, valid_launch.clone(), RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let mut bad_flag = spec(&exe, "FAKE_READY ", json_ready());
    bad_flag.arguments = vec![BackendArgument { flag: "config".into(), value: None }];
    assert!(matches!(BackendSupervisor::new(bad_flag, valid_launch.clone(), RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let mut control = spec(&exe, "FAKE_READY ", json_ready());
    control.arguments = vec![BackendArgument { flag: "--label".into(), value: Some(ArgValue::Literal("line\nbreak".into())) }];
    assert!(matches!(BackendSupervisor::new(control, valid_launch.clone(), RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let mut no_versions = spec(&exe, "FAKE_READY ", json_ready());
    no_versions.allowed_versions.clear();
    assert!(matches!(BackendSupervisor::new(no_versions, valid_launch.clone(), RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let mut reserved_env = spec(&exe, "FAKE_READY ", json_ready());
    reserved_env.environment.insert("LD_PRELOAD".into(), "/tmp/evil.so".into());
    assert!(matches!(BackendSupervisor::new(reserved_env, valid_launch.clone(), RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let mut bad_shutdown = spec(&exe, "FAKE_READY ", json_ready());
    bad_shutdown.shutdown_command = Some("STOP\nRUN".into());
    assert!(matches!(BackendSupervisor::new(bad_shutdown, valid_launch.clone(), RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let mut duplicate_flag = spec(&exe, "FAKE_READY ", json_ready());
    duplicate_flag.arguments.push(BackendArgument { flag: "--port".into(), value: Some(ArgValue::Port) });
    assert!(matches!(BackendSupervisor::new(duplicate_flag, valid_launch.clone(), RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let too_many_restarts = RestartPolicy { max_restarts: 11, ..Default::default() };
    assert!(matches!(
        BackendSupervisor::new(spec(&exe, "FAKE_READY ", json_ready()), valid_launch.clone(), too_many_restarts),
        Err(SupervisorError::Config(_))
    ));

    // GPU ids: unsafe characters, duplicates and missing env binding.
    let base = spec(&exe, "FAKE_READY ", json_ready());
    let mut bad_gpu = valid_launch.clone();
    bad_gpu.gpu_ids = vec!["GPU-1;rm".into()];
    assert!(matches!(BackendSupervisor::new(base.clone(), bad_gpu, RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let mut duplicate_gpu = valid_launch.clone();
    duplicate_gpu.gpu_ids = vec!["GPU-1".into(), "GPU-1".into()];
    assert!(matches!(BackendSupervisor::new(base.clone(), duplicate_gpu, RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let mut no_gpu_var = spec(&exe, "FAKE_READY ", json_ready());
    no_gpu_var.gpu_env_var = None;
    let mut gpu_ids = valid_launch.clone();
    gpu_ids.gpu_ids = vec!["GPU-1".into()];
    assert!(matches!(BackendSupervisor::new(no_gpu_var, gpu_ids, RestartPolicy::default()), Err(SupervisorError::Config(_))));

    // API key permissions, missing placeholder inputs, missing files and huge config.
    let open_key = valid_launch.clone();
    let key = open_key.api_key_file.clone().unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(BackendSupervisor::new(base.clone(), open_key, RestartPolicy::default()), Err(SupervisorError::Config(_))));
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    let mut no_config = valid_launch.clone();
    no_config.config_path = None;
    assert!(matches!(BackendSupervisor::new(base.clone(), no_config, RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let mut missing = valid_launch.clone();
    missing.config_path = Some(root.join("missing.json"));
    assert!(matches!(BackendSupervisor::new(base.clone(), missing, RestartPolicy::default()), Err(SupervisorError::Config(_))));
    let huge = root.join("huge.json");
    let file = fs::File::create(&huge).unwrap();
    file.set_len(8 * 1024 * 1024 + 1).unwrap();
    drop(file);
    let mut huge_config = valid_launch.clone();
    huge_config.config_path = Some(huge);
    assert!(matches!(BackendSupervisor::new(base, huge_config, RestartPolicy::default()), Err(SupervisorError::Config(_))));

    // A valid spec still starts through the AlwaysHealthy probe shape.
    let mut ok_config = spec(&exe, "FAKE_READY ", json_ready());
    ok_config.arguments.clear();
    ok_config.arguments.push(BackendArgument { flag: "--port".into(), value: Some(ArgValue::Port) });
    let supervisor = BackendSupervisor::new(
        ok_config,
        BackendLaunch { data_dir: root.join("ok"), config_path: None, model_path: None, api_key_file: None, gpu_ids: Vec::new() },
        RestartPolicy { max_restarts: 0, base_delay: Duration::ZERO },
    )
    .unwrap();
    let mut backend = supervisor.start().unwrap();
    backend.wait_healthy(&AlwaysHealthy, Duration::from_secs(1)).unwrap();
    assert!(backend.shutdown());
}
