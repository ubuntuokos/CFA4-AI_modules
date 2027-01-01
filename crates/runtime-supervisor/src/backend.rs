//! Generic, provider-agnostic supervisor for external runtime backends
//! (CFA4-AMPERITE-INTEGRATION-001 FINAL 3.4, §2.8, F4).
//!
//! The Magnitude supervisor above keeps its pinned protocol; this module is
//! the extension point for every other external backend (for example the F5
//! Amperite provider with its own `basalt serve --config` ready signal):
//!
//! - explicit absolute executable path and a version-output allowlist checked
//!   before the service starts;
//! - a declarative argument schema (flag/value pairs with fixed placeholder
//!   kinds) — registry text is never interpreted by a shell and every argument
//!   reaches the process as one `argv` entry;
//! - a clean environment containing only the supervisor's fixed entries, the
//!   declared allowlist and the explicit GPU set;
//! - provider-specific ready protocol (a configurable stdout prefix, plain
//!   line or JSON record with pid/origin checks);
//! - bounded stdout/stderr log capture, startup/shutdown timeouts, health
//!   checks, resource sampling and a bounded crash-restart budget;
//! - a recorded configuration/build identity (version, executable, config
//!   SHA-256, argument vector).
//!
//! The supervisor never downloads, installs, retries in the background or
//! runs a shell; crash restarts are explicit calls bounded by
//! [`RestartPolicy`].

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::SupervisorError;

/// Maximum accepted bytes for one backend stdout/stderr line.
pub const MAX_BACKEND_LINE_BYTES: usize = 8 * 1024;
/// Maximum characters stored for one log line.
pub const MAX_LOG_LINE_CHARS: usize = 4096;
/// Maximum number of log lines retained in the bounded in-memory ring.
pub const MAX_LOG_LINES: usize = 500;
/// Maximum accepted configuration file size when hashing identity.
pub const MAX_CONFIG_BYTES: u64 = 8 * 1024 * 1024;
/// Maximum bytes read from `/proc/<pid>/status`.
const MAX_PROC_STATUS_BYTES: usize = 64 * 1024;
/// Maximum bytes kept from the version probe's stdout/stderr.
const MAX_VERSION_OUTPUT_BYTES: usize = 64 * 1024;
/// Hard cap for configured crash restart budgets.
pub const MAX_RESTARTS_CAP: u32 = 10;
/// Maximum wait between crash restarts.
const MAX_RESTART_DELAY: Duration = Duration::from_secs(30);
/// Maximum selected GPU ids passed to one backend process.
pub const MAX_GPU_IDS: usize = 32;

/// One value slot in a declarative backend argument.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArgValue {
    /// A fixed literal from the schema (never interpreted by a shell).
    Literal(String),
    /// The config file path from [`BackendLaunch::config_path`].
    ConfigPath,
    /// The model path from [`BackendLaunch::model_path`].
    ModelPath,
    /// The private API key file path from [`BackendLaunch::api_key_file`].
    ApiKeyFile,
    /// The supervisor-allocated loopback port.
    Port,
    /// The literal loopback host `127.0.0.1`.
    LoopbackHost,
    /// The private data directory from [`BackendLaunch::data_dir`].
    DataDir,
}

/// A declarative flag/value argument. `value: None` is a bare flag.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackendArgument {
    pub flag: String,
    pub value: Option<ArgValue>,
}

/// Shape of the provider's own ready line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", rename_all_fields = "camelCase")]
pub enum ReadyFormat {
    /// The prefix itself is the complete ready signal (payload is ignored).
    Line,
    /// The prefix is followed by a JSON object, optionally bound to the child
    /// pid and to our allocated loopback origin.
    Json { require_pid: bool, require_origin: bool },
}

/// Declarative supervisor specification for one external backend.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackendSpec {
    /// Stable provider identifier recorded in the identity.
    pub provider_id: String,
    /// Explicit absolute executable path (never looked up on `PATH`).
    pub executable: PathBuf,
    /// Allowed outputs (trimmed stdout line) of the version probe.
    pub allowed_versions: Vec<String>,
    /// Arguments passed to the executable for the version probe.
    pub version_args: Vec<String>,
    /// Fixed first argument before the flags (for example `serve`).
    #[serde(default)]
    pub subcommand: Option<String>,
    /// Ask the service to stop with SIGTERM (for services that do not read stdin).
    #[serde(default)]
    pub stop_with_sigterm: bool,
    /// Declarative argument schema for the service process.
    pub arguments: Vec<BackendArgument>,
    /// Provider-specific stdout ready prefix.
    pub ready_prefix: String,
    /// How the ready line after the prefix is interpreted.
    pub ready_format: ReadyFormat,
    /// Extra environment allowlist entries (no secrets; secrets use files).
    pub environment: BTreeMap<String, String>,
    /// Environment variable receiving the comma-separated GPU id set.
    pub gpu_env_var: Option<String>,
    /// Optional single line written to stdin on orderly shutdown (no newline).
    pub shutdown_command: Option<String>,
    pub startup_timeout: Duration,
    pub shutdown_timeout: Duration,
    /// Optional build identifier from the provider's build manifest.
    pub declared_build_id: Option<String>,
}

/// Inputs resolved for one launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendLaunch {
    /// Private data directory (absolute); becomes `HOME` and the cache root.
    pub data_dir: PathBuf,
    pub config_path: Option<PathBuf>,
    pub model_path: Option<PathBuf>,
    pub api_key_file: Option<PathBuf>,
    /// Selected GPU ids (for example UUIDs or PCI addresses).
    pub gpu_ids: Vec<String>,
}

/// Recorded configuration and build identity of a launched backend.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendIdentity {
    pub provider_id: String,
    pub executable: PathBuf,
    pub executable_size_bytes: u64,
    pub observed_version: String,
    pub declared_build_id: Option<String>,
    pub config_sha256: Option<String>,
    pub arguments: Vec<String>,
}

/// Which stream a retained log line came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogStream {
    Stdout,
    Stderr,
}

/// One bounded log line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendLogLine {
    pub stream: LogStream,
    pub text: String,
    pub truncated: bool,
}

/// Snapshot of the backend process state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum HealthState {
    Healthy,
    Exited(String),
}

/// Bounded process resource sample read from Linux `/proc`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessResources {
    pub rss_bytes: Option<u64>,
    pub peak_rss_bytes: Option<u64>,
    pub threads: Option<u32>,
    pub state: Option<String>,
}

/// A health probe run after the provider reported ready.
pub trait HealthProbe: Send + Sync {
    fn check(&self, pid: u32) -> Result<bool, String>;
}

/// Loopback TCP connect health probe. Non-loopback addresses are refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TcpHealthProbe {
    pub address: SocketAddr,
}

impl TcpHealthProbe {
    pub fn new(address: SocketAddr) -> Result<Self, SupervisorError> {
        if !address.ip().is_loopback() {
            return Err(SupervisorError::Config("health probe address must be loopback".into()));
        }
        Ok(Self { address })
    }
}

impl HealthProbe for TcpHealthProbe {
    fn check(&self, _pid: u32) -> Result<bool, String> {
        if !self.address.ip().is_loopback() {
            return Err("health probe address is not loopback".into());
        }
        match TcpStream::connect_timeout(&self.address, Duration::from_millis(100)) {
            Ok(stream) => {
                drop(stream);
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Crash restart policy. Restarts only happen through explicit
/// [`BackendSupervisor::restart`] calls; there is no uncontrolled loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestartPolicy {
    pub max_restarts: u32,
    pub base_delay: Duration,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self { max_restarts: 2, base_delay: Duration::from_millis(250) }
    }
}

impl BackendSpec {
    /// Validates the specification before any process is started.
    pub fn validate(&self) -> Result<(), SupervisorError> {
        let bad = |m: String| Err(SupervisorError::Config(m));
        if self.provider_id.is_empty()
            || self.provider_id.len() > 64
            || !self.provider_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
        {
            return bad("provider_id must be 1..=64 of [A-Za-z0-9_.-]".into());
        }
        validate_executable_path(&self.executable)?;
        if self.allowed_versions.is_empty() || self.allowed_versions.len() > 16 {
            return bad("allowed_versions must contain 1..=16 entries".into());
        }
        for version in &self.allowed_versions {
            check_printable("allowed version", version, 1, 128)?;
        }
        if self.version_args.len() > 16 {
            return bad("version_args must contain at most 16 entries".into());
        }
        for arg in &self.version_args {
            check_printable("version argument", arg, 0, 128)?;
        }
        if let Some(sub) = &self.subcommand
            && (sub.is_empty() || sub.len() > 32 || !sub.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') || sub.starts_with('-'))
        {
            return bad("subcommand must be 1..=32 of [a-z-] and not start with -".into());
        }
        if self.arguments.len() > 64 {
            return bad("argument schema must contain at most 64 entries".into());
        }
        let mut flags = BTreeSet::new();
        for arg in &self.arguments {
            validate_flag(&arg.flag)?;
            if !flags.insert(arg.flag.as_str()) {
                return bad(format!("duplicate argument flag {}", arg.flag));
            }
            if let Some(ArgValue::Literal(value)) = &arg.value {
                check_printable("literal argument", value, 0, 512)?;
            }
        }
        check_printable("ready_prefix", &self.ready_prefix, 1, 128)?;
        if self.ready_prefix.trim().is_empty() {
            return bad("ready_prefix must not be whitespace only".into());
        }
        if self.environment.len() > 64 {
            return bad("environment allowlist must contain at most 64 entries".into());
        }
        for (name, value) in &self.environment {
            validate_env_name(name)?;
            check_printable("environment value", value, 0, 512)?;
            if is_reserved_env(name) || self.gpu_env_var.as_deref() == Some(name.as_str()) {
                return bad(format!("environment entry {name} is reserved by the supervisor"));
            }
        }
        if let Some(name) = &self.gpu_env_var {
            validate_env_name(name)?;
            if is_reserved_env(name) {
                return bad(format!("gpu_env_var {name} is reserved by the supervisor"));
            }
        }
        if let Some(command) = &self.shutdown_command {
            check_printable("shutdown_command", command, 1, 512)?;
        }
        if self.startup_timeout.is_zero() || self.shutdown_timeout.is_zero() {
            return bad("timeouts must be non-zero".into());
        }
        if let Some(build) = &self.declared_build_id {
            check_printable("declared_build_id", build, 1, 128)?;
        }
        Ok(())
    }
}

impl BackendLaunch {
    /// Validates launch inputs against the argument schema.
    pub fn validate(&self, spec: &BackendSpec) -> Result<(), SupervisorError> {
        check_path(&self.data_dir, "data_dir")?;
        if self.gpu_ids.len() > MAX_GPU_IDS {
            return Err(SupervisorError::Config(format!("at most {MAX_GPU_IDS} gpu ids may be passed")));
        }
        let mut seen = BTreeSet::new();
        for id in &self.gpu_ids {
            check_printable("gpu id", id, 1, 64)?;
            if !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b':' || b == b'-') {
                return Err(SupervisorError::Config(format!("gpu id {id:?} contains unsupported characters")));
            }
            if !seen.insert(id.as_str()) {
                return Err(SupervisorError::Config(format!("duplicate gpu id {id}")));
            }
        }
        if !self.gpu_ids.is_empty() && spec.gpu_env_var.is_none() {
            return Err(SupervisorError::Config("gpu ids were given but the schema has no gpu_env_var".into()));
        }
        if let Some(path) = &self.config_path {
            validate_regular_file(path, "config_path", MAX_CONFIG_BYTES)?;
        }
        if let Some(path) = &self.model_path {
            validate_regular_file(path, "model_path", u64::MAX)?;
        }
        if let Some(path) = &self.api_key_file {
            validate_regular_file(path, "api_key_file", 1024 * 1024)?;
            let meta = std::fs::metadata(path).map_err(|e| SupervisorError::Config(format!("api_key_file: {e}")))?;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(SupervisorError::Config("api_key_file must not be accessible by group or others".into()));
            }
        }
        for arg in &spec.arguments {
            match &arg.value {
                Some(ArgValue::ConfigPath) if self.config_path.is_none() => {
                    return Err(SupervisorError::Config(format!("argument {} requires config_path", arg.flag)));
                }
                Some(ArgValue::ModelPath) if self.model_path.is_none() => {
                    return Err(SupervisorError::Config(format!("argument {} requires model_path", arg.flag)));
                }
                Some(ArgValue::ApiKeyFile) if self.api_key_file.is_none() => {
                    return Err(SupervisorError::Config(format!("argument {} requires api_key_file", arg.flag)));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// Supervisor owning one backend schema, launch input and restart budget.
pub struct BackendSupervisor {
    spec: BackendSpec,
    launch: BackendLaunch,
    policy: RestartPolicy,
    initial_started: AtomicBool,
    restarts_used: AtomicU32,
}

impl BackendSupervisor {
    pub fn new(spec: BackendSpec, launch: BackendLaunch, policy: RestartPolicy) -> Result<Self, SupervisorError> {
        spec.validate()?;
        launch.validate(&spec)?;
        if policy.max_restarts > MAX_RESTARTS_CAP {
            return Err(SupervisorError::Config(format!("max_restarts must be at most {MAX_RESTARTS_CAP}")));
        }
        if policy.base_delay > Duration::from_secs(60) {
            return Err(SupervisorError::Config("restart base_delay must be at most 60s".into()));
        }
        Ok(Self { spec, launch, policy, initial_started: AtomicBool::new(false), restarts_used: AtomicU32::new(0) })
    }

    pub fn spec(&self) -> &BackendSpec {
        &self.spec
    }

    pub fn launch_config(&self) -> &BackendLaunch {
        &self.launch
    }

    pub fn restarts_used(&self) -> u32 {
        self.restarts_used.load(Ordering::SeqCst)
    }

    /// Launches the backend once. A second initial launch is refused; use
    /// [`Self::restart`] which consumes the bounded restart budget.
    pub fn start(&self) -> Result<ManagedBackend, SupervisorError> {
        if self.initial_started.swap(true, Ordering::SeqCst) {
            return Err(SupervisorError::AlreadyStarted);
        }
        self.launch_once()
    }

    /// Stops the previous backend (if any), waits a bounded backoff, and
    /// relaunches while the restart budget allows it. A failed relaunch also
    /// consumes budget; once exhausted [`SupervisorError::RestartBudgetExhausted`]
    /// is returned and no process is started.
    pub fn restart(&self, previous: Option<ManagedBackend>) -> Result<ManagedBackend, SupervisorError> {
        if let Some(mut backend) = previous {
            let _ = backend.shutdown();
        }
        let attempt = self
            .restarts_used
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < self.policy.max_restarts).then_some(n.saturating_add(1)))
            .map_err(|_| SupervisorError::RestartBudgetExhausted)?;
        if !self.policy.base_delay.is_zero() {
            let factor = 1u32.checked_shl(attempt).unwrap_or(u32::MAX);
            let delay = self.policy.base_delay.saturating_mul(factor).min(MAX_RESTART_DELAY);
            thread::sleep(delay);
        }
        self.launch_once()
    }

    /// Convenience: start once and retry only while the restart budget lasts.
    pub fn start_with_retries(&self) -> Result<ManagedBackend, SupervisorError> {
        let mut last_error = match self.start() {
            Ok(backend) => return Ok(backend),
            Err(e) => e,
        };
        loop {
            match self.restart(None) {
                Ok(backend) => return Ok(backend),
                Err(SupervisorError::RestartBudgetExhausted) => return Err(last_error),
                Err(e) => last_error = e,
            }
        }
    }

    fn launch_once(&self) -> Result<ManagedBackend, SupervisorError> {
        self.spec.validate()?;
        self.launch.validate(&self.spec)?;
        let data_dir = &self.launch.data_dir;
        let cache_dir = data_dir.join("cache");
        let tmp_dir = data_dir.join("tmp");
        for dir in [data_dir.clone(), cache_dir.clone(), tmp_dir.clone()] {
            std::fs::create_dir_all(&dir).map_err(|e| SupervisorError::System(format!("{}: {e}", dir.display())))?;
        }
        validate_executable_path(&self.spec.executable)?;
        let config_sha256 = match &self.launch.config_path {
            Some(path) => Some(sha256_file(path, MAX_CONFIG_BYTES, "config_path")?),
            None => None,
        };
        let observed_version = probe_version(&self.spec.executable, &self.spec.version_args, data_dir, &self.spec.allowed_versions)?;
        let executable_size_bytes = std::fs::metadata(&self.spec.executable).map_err(|e| SupervisorError::Config(format!("executable metadata: {e}")))?.len();
        let executable = std::fs::canonicalize(&self.spec.executable).map_err(|e| SupervisorError::Config(format!("executable canonical path: {e}")))?;
        let port = free_loopback_port()?;
        let expected_origin = format!("http://127.0.0.1:{port}");
        let mut args: Vec<String> = self.spec.subcommand.iter().cloned().collect();
        for arg in &self.spec.arguments {
            args.push(arg.flag.clone());
            if let Some(value) = &arg.value {
                args.push(resolve_arg(value, &self.launch, port)?);
            }
        }
        let identity = BackendIdentity {
            provider_id: self.spec.provider_id.clone(),
            executable,
            executable_size_bytes,
            observed_version,
            declared_build_id: self.spec.declared_build_id.clone(),
            config_sha256,
            arguments: args.clone(),
        };

        let mut command = Command::new(&self.spec.executable);
        command
            .args(&args)
            .env_clear()
            .env("HOME", data_dir)
            .env("TMPDIR", &tmp_dir)
            .env("XDG_CACHE_HOME", &cache_dir)
            .env("LD_LIBRARY_PATH", "")
            .env("RUST_BACKTRACE", "0");
        for (name, value) in &self.spec.environment {
            command.env(name, value);
        }
        if let Some(name) = &self.spec.gpu_env_var {
            command.env(name, self.launch.gpu_ids.join(","));
        }
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
        let mut child = command.spawn().map_err(|e| SupervisorError::Spawn(format!("{}: {e}", self.spec.executable.display())))?;
        let stdin = child.stdin.take();
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SupervisorError::Spawn("no stdout pipe".into()));
        };
        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SupervisorError::Spawn("no stderr pipe".into()));
        };
        let child_pid = child.id();
        let logs = Arc::new(Mutex::new(VecDeque::new()));
        let (tx, rx) = mpsc::channel::<ReadyEvent>();
        let stdout_logs = Arc::clone(&logs);
        let prefix = self.spec.ready_prefix.clone();
        let format = self.spec.ready_format.clone();
        let expected_origin_for_reader = expected_origin.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut ready_sent = false;
            loop {
                match read_bounded_line(&mut reader, MAX_BACKEND_LINE_BYTES) {
                    Ok(Some(line)) => {
                        let (text, was_truncated) = bounded_line_text(&line);
                        push_log(&stdout_logs, LogStream::Stdout, &text, was_truncated);
                        if !ready_sent && text.starts_with(&prefix) {
                            ready_sent = true;
                            let payload = text.get(prefix.len()..).unwrap_or("");
                            match parse_ready(&format, payload, child_pid, &expected_origin_for_reader) {
                                Ok(json) => {
                                    let _ = tx.send(ReadyEvent::Ready { line: text.clone(), json });
                                }
                                Err(message) => {
                                    let _ = tx.send(ReadyEvent::Bad(message));
                                }
                            }
                        }
                    }
                    Ok(None) => {
                        if !ready_sent {
                            let _ = tx.send(ReadyEvent::Eof);
                        }
                        break;
                    }
                    Err(_) => {
                        if !ready_sent {
                            let _ = tx.send(ReadyEvent::Eof);
                        }
                        break;
                    }
                }
            }
        });
        let stderr_logs = Arc::clone(&logs);
        thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            while let Ok(Some(line)) = read_bounded_line(&mut reader, MAX_BACKEND_LINE_BYTES) {
                let (text, was_truncated) = bounded_line_text(&line);
                push_log(&stderr_logs, LogStream::Stderr, &text, was_truncated);
            }
        });

        let fail = |child: &mut Child, error: SupervisorError| -> Result<ManagedBackend, SupervisorError> {
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        };
        let event = match rx.recv_timeout(self.spec.startup_timeout) {
            Ok(event) => event,
            Err(mpsc::RecvTimeoutError::Timeout) => return fail(&mut child, SupervisorError::StartupTimeout),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let status = child.try_wait().ok().flatten().map(|s| s.to_string()).unwrap_or_else(|| "unknown".into());
                return Err(SupervisorError::ExitedEarly(status));
            }
        };
        match event {
            ReadyEvent::Ready { line, json } => Ok(ManagedBackend {
                child,
                stdin,
                identity,
                ready_line: clip_chars(&line, MAX_BACKEND_LINE_BYTES),
                ready_json: json,
                logs,
                shutdown_command: self.spec.shutdown_command.clone(),
                stop_with_sigterm: self.spec.stop_with_sigterm,
                shutdown_timeout: self.spec.shutdown_timeout,
                exit_status: None,
            }),
            ReadyEvent::Bad(message) => fail(&mut child, SupervisorError::BadReadyRecord(message)),
            ReadyEvent::Eof => {
                let deadline = Instant::now() + Duration::from_millis(200);
                let status = loop {
                    match child.try_wait() {
                        Ok(Some(status)) => break Ok(status.to_string()),
                        Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                        Ok(None) => break Err("process exited before ready but did not report a status".into()),
                        Err(e) => break Err(e.to_string()),
                    }
                };
                match status {
                    Ok(status) => Err(SupervisorError::ExitedEarly(status)),
                    Err(e) => fail(&mut child, SupervisorError::ExitedEarly(e)),
                }
            }
        }
    }
}

enum ReadyEvent {
    Ready { line: String, json: Option<serde_json::Value> },
    Bad(String),
    Eof,
}

/// A running supervised backend. Dropping it shuts the process down.
pub struct ManagedBackend {
    child: Child,
    stdin: Option<ChildStdin>,
    identity: BackendIdentity,
    ready_line: String,
    ready_json: Option<serde_json::Value>,
    logs: Arc<Mutex<VecDeque<BackendLogLine>>>,
    shutdown_command: Option<String>,
    stop_with_sigterm: bool,
    shutdown_timeout: Duration,
    exit_status: Option<String>,
}

impl ManagedBackend {
    pub fn identity(&self) -> &BackendIdentity {
        &self.identity
    }

    pub fn ready_line(&self) -> &str {
        &self.ready_line
    }

    pub fn ready_json(&self) -> Option<&serde_json::Value> {
        self.ready_json.as_ref()
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Bounded log snapshot; lines before the ready signal and stderr included.
    pub fn logs(&self) -> Vec<BackendLogLine> {
        self.logs.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect()
    }

    /// Current process state from `try_wait`.
    pub fn health(&mut self) -> Result<HealthState, SupervisorError> {
        if let Some(status) = &self.exit_status {
            return Ok(HealthState::Exited(status.clone()));
        }
        match self.child.try_wait() {
            Ok(Some(status)) => {
                let status = status.to_string();
                self.exit_status = Some(status.clone());
                Ok(HealthState::Exited(status))
            }
            Ok(None) => Ok(HealthState::Healthy),
            Err(e) => Err(SupervisorError::System(e.to_string())),
        }
    }

    pub fn is_alive(&mut self) -> Result<bool, SupervisorError> {
        Ok(matches!(self.health()?, HealthState::Healthy))
    }

    /// Waits up to `timeout` for the process to exit, returning its status if it did.
    pub fn wait_for_exit(&mut self, timeout: Duration) -> Result<Option<String>, SupervisorError> {
        if let Some(status) = &self.exit_status {
            return Ok(Some(status.clone()));
        }
        let deadline = Instant::now() + timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    let status = status.to_string();
                    self.exit_status = Some(status.clone());
                    return Ok(Some(status));
                }
                Ok(None) => {}
                Err(e) => return Err(SupervisorError::System(e.to_string())),
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Polls a provider-specific health probe until it reports healthy, the
    /// process exits, or `timeout` elapses. Probe errors are retried until the
    /// deadline so a server still binding its loopback port is not killed.
    pub fn wait_healthy(&mut self, probe: &dyn HealthProbe, timeout: Duration) -> Result<(), SupervisorError> {
        if timeout.is_zero() {
            return Err(SupervisorError::Config("health timeout must be non-zero".into()));
        }
        let deadline = Instant::now() + timeout;
        let pid = self.child.id();
        loop {
            if let Some(status) = self.wait_for_exit(Duration::ZERO)? {
                return Err(SupervisorError::ExitedBeforeHealth(status));
            }
            if let Ok(true) = probe.check(pid) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(SupervisorError::HealthTimeout(format!("pid {pid} did not pass its health probe within {} ms", timeout.as_millis())));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Best-effort bounded resource sample from `/proc/<pid>/status`.
    pub fn sample_resources(&self) -> Option<ProcessResources> {
        let pid = self.child.id();
        let file = File::open(format!("/proc/{pid}/status")).ok()?;
        let mut limited = file.take(MAX_PROC_STATUS_BYTES as u64);
        let mut bytes = Vec::new();
        limited.read_to_end(&mut bytes).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        let mut sample = ProcessResources::default();
        let mut seen = false;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                sample.rss_bytes = parse_kb(rest);
                seen |= sample.rss_bytes.is_some();
            } else if let Some(rest) = line.strip_prefix("VmHWM:") {
                sample.peak_rss_bytes = parse_kb(rest);
                seen |= sample.peak_rss_bytes.is_some();
            } else if let Some(rest) = line.strip_prefix("Threads:") {
                sample.threads = rest.split_whitespace().next().and_then(|v| v.parse::<u32>().ok());
                seen |= sample.threads.is_some();
            } else if let Some(rest) = line.strip_prefix("State:") {
                let state = rest.trim();
                if !state.is_empty() {
                    sample.state = Some(clip_chars(state, 64));
                    seen = true;
                }
            }
        }
        seen.then_some(sample)
    }

    /// Orderly shutdown: optional provider shutdown line on stdin, then stdin
    /// EOF, then a bounded wait, then a kill. Returns `true` when the process
    /// stopped by itself within the shutdown timeout.
    pub fn shutdown(&mut self) -> bool {
        if self.exit_status.is_some() {
            return true;
        }
        if let Ok(Some(status)) = self.child.try_wait() {
            self.exit_status = Some(status.to_string());
            return true;
        }
        if let Some(mut stdin) = self.stdin.take()
            && let Some(command) = &self.shutdown_command
        {
            let _ = stdin.write_all(command.as_bytes());
            let _ = stdin.write_all(b"\n");
            let _ = stdin.flush();
        }
        if self.stop_with_sigterm {
            // The child is not reaped yet, so its pid cannot belong to anyone else.
            // `/bin/kill` keeps the crate free of `unsafe`; on failure the kill below still stops it.
            let _ = Command::new("/bin/kill")
                .env_clear()
                .args(["-TERM", &self.child.id().to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let deadline = Instant::now() + self.shutdown_timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    self.exit_status = Some(status.to_string());
                    return true;
                }
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                _ => break,
            }
        }
        let _ = self.child.kill();
        if let Ok(status) = self.child.wait() {
            self.exit_status = Some(status.to_string());
        }
        false
    }

    /// Immediate forced termination (kill + wait).
    pub fn terminate(&mut self) -> Option<String> {
        if let Some(status) = &self.exit_status {
            return Some(status.clone());
        }
        let _ = self.child.kill();
        let status = self.child.wait().ok().map(|s| s.to_string());
        if let Some(status) = &status {
            self.exit_status = Some(status.clone());
        }
        status
    }
}

impl Drop for ManagedBackend {
    fn drop(&mut self) {
        if self.exit_status.is_none() {
            if let Ok(Some(status)) = self.child.try_wait() {
                self.exit_status = Some(status.to_string());
            } else {
                let _ = self.shutdown();
            }
        }
    }
}

struct BoundedLine {
    bytes: Vec<u8>,
    truncated: bool,
}

fn read_bounded_line<R: Read>(reader: &mut BufReader<R>, limit: usize) -> std::io::Result<Option<BoundedLine>> {
    let mut out = Vec::new();
    let mut truncated = false;
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            if out.is_empty() && !truncated {
                return Ok(None);
            }
            return Ok(Some(BoundedLine { bytes: out, truncated }));
        }
        let newline = buf.iter().position(|b| *b == b'\n');
        let take = newline.map_or(buf.len(), |pos| pos + 1);
        if out.len() < limit {
            let room = limit.saturating_sub(out.len());
            let copy = take.min(room);
            out.extend_from_slice(&buf[..copy]);
            if copy < take {
                truncated = true;
            }
        } else {
            truncated = true;
        }
        reader.consume(take);
        if newline.is_some() {
            return Ok(Some(BoundedLine { bytes: out, truncated }));
        }
    }
}

fn bounded_line_text(line: &BoundedLine) -> (String, bool) {
    let text = String::from_utf8_lossy(&line.bytes);
    let trimmed = text.trim_end_matches(&['\r', '\n'][..]);
    let was_long = trimmed.chars().count() > MAX_LOG_LINE_CHARS;
    (trimmed.to_owned(), line.truncated || was_long)
}

fn push_log(logs: &Arc<Mutex<VecDeque<BackendLogLine>>>, stream: LogStream, text: &str, line_truncated: bool) {
    let was_long = text.chars().count() > MAX_LOG_LINE_CHARS;
    let truncated = line_truncated || was_long;
    let mut stored = if truncated { clip_chars(text, MAX_LOG_LINE_CHARS.saturating_sub(3)) } else { text.to_owned() };
    if truncated {
        stored.push_str("...");
    }
    let mut guard = logs.lock().unwrap_or_else(PoisonError::into_inner);
    guard.push_back(BackendLogLine { stream, text: stored, truncated });
    while guard.len() > MAX_LOG_LINES {
        guard.pop_front();
    }
}

fn parse_ready(format: &ReadyFormat, payload: &str, child_pid: u32, expected_origin: &str) -> Result<Option<serde_json::Value>, String> {
    match format {
        ReadyFormat::Line => Ok(None),
        ReadyFormat::Json { require_pid, require_origin } => {
            let value: serde_json::Value = serde_json::from_str(payload).map_err(|e| format!("invalid ready JSON: {e}"))?;
            let object = value.as_object().ok_or_else(|| "ready record is not a JSON object".to_owned())?;
            if *require_pid {
                let pid = object.get("pid").and_then(serde_json::Value::as_u64).ok_or_else(|| "ready record is missing a numeric pid".to_owned())?;
                if pid != u64::from(child_pid) {
                    return Err(format!("ready pid {pid} is not the child pid {child_pid}"));
                }
            }
            if *require_origin {
                let origin = object.get("origin").and_then(serde_json::Value::as_str).ok_or_else(|| "ready record is missing an origin".to_owned())?;
                if origin != expected_origin {
                    return Err(format!("ready origin {origin:?} is not {expected_origin:?}"));
                }
            }
            Ok(Some(value))
        }
    }
}

fn probe_version(executable: &Path, version_args: &[String], data_dir: &Path, allowed_versions: &[String]) -> Result<String, SupervisorError> {
    let timeout = Duration::from_secs(5);
    let mut child = Command::new(executable)
        .args(version_args)
        .env_clear()
        .env("HOME", data_dir)
        .env("LD_LIBRARY_PATH", "")
        .env("RUST_BACKTRACE", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| SupervisorError::Spawn(format!("version probe {}: {e}", executable.display())))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (tx, rx) = mpsc::channel::<(bool, Vec<u8>)>();
    if let Some(stdout) = stdout {
        let tx = tx.clone();
        thread::spawn(move || {
            let bytes = drain_capped(stdout, MAX_VERSION_OUTPUT_BYTES);
            let _ = tx.send((true, bytes));
        });
    }
    if let Some(stderr) = stderr {
        let tx = tx.clone();
        thread::spawn(move || {
            let bytes = drain_capped(stderr, MAX_VERSION_OUTPUT_BYTES);
            let _ = tx.send((false, bytes));
        });
    }
    drop(tx);
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SupervisorError::VersionTimeout);
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SupervisorError::System(e.to_string()));
            }
        }
    };
    let mut stdout_bytes = Vec::new();
    let mut stderr_bytes = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match rx.recv_timeout(remaining) {
            Ok((true, bytes)) => stdout_bytes = bytes,
            Ok((false, bytes)) => stderr_bytes = bytes,
            Err(_) => break,
        }
    }
    if !status.success() {
        return Err(SupervisorError::VersionRejected(format!("version command exited with {status}")));
    }
    let stdout = String::from_utf8_lossy(&stdout_bytes);
    for line in stdout.lines() {
        let trimmed = line.trim();
        if allowed_versions.iter().any(|allowed| allowed == trimmed) {
            return Ok(trimmed.to_owned());
        }
    }
    let first = stdout.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    let stderr = String::from_utf8_lossy(&stderr_bytes);
    let stderr_first = stderr.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    let hint = if !first.is_empty() {
        clip_chars(first, 120)
    } else if !stderr_first.is_empty() {
        clip_chars(stderr_first, 120)
    } else {
        "<empty>".into()
    };
    Err(SupervisorError::VersionRejected(format!("version output not allowlisted: {hint}")))
}

fn drain_capped<R: Read>(mut reader: R, limit: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = limit.saturating_sub(kept.len());
                let copy = n.min(room);
                kept.extend_from_slice(&buf[..copy]);
            }
        }
    }
    kept
}

fn resolve_arg(value: &ArgValue, launch: &BackendLaunch, port: u16) -> Result<String, SupervisorError> {
    let path_text = |path: &Path, what: &str| -> Result<String, SupervisorError> {
        path.to_str().map(str::to_owned).ok_or_else(|| SupervisorError::Config(format!("{what} is not valid UTF-8")))
    };
    match value {
        ArgValue::Literal(text) => Ok(text.clone()),
        ArgValue::ConfigPath => {
            launch.config_path.as_deref().ok_or_else(|| SupervisorError::Config("config_path is missing".into())).and_then(|p| path_text(p, "config_path"))
        }
        ArgValue::ModelPath => {
            launch.model_path.as_deref().ok_or_else(|| SupervisorError::Config("model_path is missing".into())).and_then(|p| path_text(p, "model_path"))
        }
        ArgValue::ApiKeyFile => {
            launch.api_key_file.as_deref().ok_or_else(|| SupervisorError::Config("api_key_file is missing".into())).and_then(|p| path_text(p, "api_key_file"))
        }
        ArgValue::DataDir => path_text(&launch.data_dir, "data_dir"),
        ArgValue::Port => Ok(port.to_string()),
        ArgValue::LoopbackHost => Ok("127.0.0.1".into()),
    }
}

fn free_loopback_port() -> Result<u16, SupervisorError> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).map_err(|e| SupervisorError::System(e.to_string()))?;
    listener.local_addr().map(|addr| addr.port()).map_err(|e| SupervisorError::System(e.to_string()))
}

fn sha256_file(path: &Path, limit: u64, what: &str) -> Result<String, SupervisorError> {
    let meta = std::fs::metadata(path).map_err(|e| SupervisorError::Config(format!("{what}: {e}")))?;
    if !meta.is_file() {
        return Err(SupervisorError::Config(format!("{what} is not a regular file")));
    }
    if meta.len() > limit {
        return Err(SupervisorError::Config(format!("{what} exceeds {limit} bytes")));
    }
    let file = File::open(path).map_err(|e| SupervisorError::Config(format!("{what}: {e}")))?;
    let mut reader = file.take(limit.saturating_add(1));
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).map_err(|e| SupervisorError::Config(format!("{what}: {e}")))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(SupervisorError::Config(format!("{what} exceeds {limit} bytes")));
    }
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

fn validate_executable_path(path: &Path) -> Result<(), SupervisorError> {
    check_path(path, "executable")?;
    let meta = std::fs::metadata(path).map_err(|e| SupervisorError::Config(format!("executable: {e}")))?;
    if !meta.is_file() {
        return Err(SupervisorError::Config("executable is not a regular file".into()));
    }
    if meta.permissions().mode() & 0o111 == 0 {
        return Err(SupervisorError::Config("executable is not executable".into()));
    }
    Ok(())
}

fn validate_regular_file(path: &Path, what: &str, max_bytes: u64) -> Result<(), SupervisorError> {
    check_path(path, what)?;
    let meta = std::fs::metadata(path).map_err(|e| SupervisorError::Config(format!("{what}: {e}")))?;
    if !meta.is_file() {
        return Err(SupervisorError::Config(format!("{what} is not a regular file")));
    }
    if meta.len() > max_bytes {
        return Err(SupervisorError::Config(format!("{what} exceeds {max_bytes} bytes")));
    }
    Ok(())
}

fn check_path(path: &Path, what: &str) -> Result<(), SupervisorError> {
    if !path.is_absolute() {
        return Err(SupervisorError::Config(format!("{what} must be an absolute path")));
    }
    let text = path.to_str().ok_or_else(|| SupervisorError::Config(format!("{what} is not valid UTF-8")))?;
    check_printable(what, text, 1, 4096)
}

fn check_printable(what: &str, text: &str, min: usize, max: usize) -> Result<(), SupervisorError> {
    let len = text.len();
    if len < min || len > max || text.chars().any(char::is_control) {
        return Err(SupervisorError::Config(format!("{what} must be {min}..={max} printable characters")));
    }
    Ok(())
}

fn validate_flag(flag: &str) -> Result<(), SupervisorError> {
    if !flag.starts_with("--") || flag.len() < 3 || flag.len() > 64 {
        return Err(SupervisorError::Config(format!("argument flag {flag:?} must be --name")));
    }
    let name = flag.get(2..).unwrap_or("");
    if !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        return Err(SupervisorError::Config(format!("argument flag {flag:?} must be --[a-z0-9-]")));
    }
    Ok(())
}

fn validate_env_name(name: &str) -> Result<(), SupervisorError> {
    if name.is_empty()
        || name.len() > 64
        || !name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        || !name.as_bytes().first().is_some_and(|b| b.is_ascii_uppercase())
    {
        return Err(SupervisorError::Config(format!("environment name {name:?} must be [A-Z][A-Z0-9_]* (1..=64)")));
    }
    Ok(())
}

fn is_reserved_env(name: &str) -> bool {
    matches!(name, "PATH" | "HOME" | "TMPDIR" | "LD_LIBRARY_PATH" | "LD_PRELOAD" | "RUST_BACKTRACE" | "XDG_CACHE_HOME")
}

fn parse_kb(rest: &str) -> Option<u64> {
    let value = rest.split_whitespace().next()?.parse::<u64>().ok()?;
    value.checked_mul(1024)
}

fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    if max <= 3 {
        return text.chars().take(max).collect();
    }
    let mut out: String = text.chars().take(max - 3).collect();
    out.push_str("...");
    out
}
