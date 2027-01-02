//! Supervisor of the pinned Magnitude inference service (plan F2, S3, S4, S6).
//!
//! The service runs as a **separate process** (it contains ~4 100 `unsafe` sites and a
//! different toolchain; plan D2). This crate follows its managed-launch protocol:
//! `serve --bind 127.0.0.1:PORT --exit-on-stdin-eof --installation …`, the private token in
//! `MAGNITUDE_ICN_AUTH_TOKEN`, its own process group, a `MAGNITUDE_ICN_READY {json}` line on
//! stdout, and `{"type":"shutdown"}` on stdin. It never downloads and never retries on its own.

pub mod audio;
pub mod backend;
pub mod egress;
pub mod floor;
pub mod process;
mod token;

pub use audio::{AudioWorkerConfig, HardwareFloor, RunningAudioWorker, restart_audio_worker, start_audio_worker};
pub use floor::{
    AI_RAM_FLOOR_BYTES, AI_VRAM_FLOOR_BYTES, AiHardwareFloor, DEFAULT_AI_RAM_FLOOR_BYTES, DEFAULT_AI_VRAM_FLOOR_BYTES, ENV_AI_RAM_FLOOR_BYTES,
    ENV_AI_VRAM_FLOOR_BYTES,
};
pub use process::{ChildSpec, ManagedChild};

use std::{
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;

pub use token::SessionToken;

/// The line prefix the service prints on stdout when it is ready.
pub const READY_PREFIX: &str = "MAGNITUDE_ICN_READY ";
/// The HTTP API version this supervisor was written against (upstream `API_VERSION`).
pub const SUPPORTED_API_VERSION: u32 = 2;
const MAX_READY_LINE_BYTES: usize = 8 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SupervisorError {
    #[error("invalid supervisor configuration: {0}")]
    Config(String),
    #[error("cannot start the service: {0}")]
    Spawn(String),
    #[error("the service did not become ready in time")]
    StartupTimeout,
    #[error("the service exited before it was ready (status {0})")]
    ExitedEarly(String),
    #[error("the service reported an unexpected ready record: {0}")]
    BadReadyRecord(String),
    #[error("system error: {0}")]
    System(String),
    #[error("the backend was already started; use the bounded restart path")]
    AlreadyStarted,
    #[error("the backend executable or version is not allowlisted: {0}")]
    VersionRejected(String),
    #[error("the backend version check did not finish in time")]
    VersionTimeout,
    #[error("the backend did not pass its health check in time: {0}")]
    HealthTimeout(String),
    #[error("the backend exited before passing its health check (status {0})")]
    ExitedBeforeHealth(String),
    #[error("the service held a non-loopback socket and was stopped: {0}")]
    EgressViolation(String),
    #[error("the backend crash restart budget is exhausted")]
    RestartBudgetExhausted,
}

/// The GPUs the child may use (CFA4-VRAMSHARE-001 26.4). Empty lists mean no GPU at all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GpuAllowance {
    /// NVML UUIDs, given to CUDA as `CUDA_VISIBLE_DEVICES`.
    pub cuda_uuids: Vec<String>,
    /// Vulkan device indices, given to ggml as `GGML_VK_VISIBLE_DEVICES`.
    pub vulkan_devices: Vec<u32>,
}

impl GpuAllowance {
    fn env(&self) -> [(&'static str, String); 2] {
        let vulkan: Vec<String> = self.vulkan_devices.iter().map(u32::to_string).collect();
        [("CUDA_VISIBLE_DEVICES", self.cuda_uuids.join(",")), ("GGML_VK_VISIBLE_DEVICES", vulkan.join(","))]
    }
}

/// What to start. Every path must be absolute.
#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    /// `<installation>/installation.json`.
    pub installation: PathBuf,
    /// Private data directory: becomes `HOME`, the model store and the cache root live below it.
    pub data_dir: PathBuf,
    /// The user's model files are registered by the CFA4 model manager, not stored here.
    pub instance_id: String,
    pub startup_timeout: Duration,
    pub shutdown_timeout: Duration,
    /// `None` leaves the GPU choice to the service, as before the allowance existed.
    pub gpus: Option<GpuAllowance>,
}

impl SupervisorConfig {
    pub fn validate(&self) -> Result<(), SupervisorError> {
        let bad = |m: &str| Err(SupervisorError::Config(m.into()));
        if !self.installation.is_absolute() || self.installation.file_name().and_then(|n| n.to_str()) != Some("installation.json") {
            return bad("installation must be an absolute path to installation.json");
        }
        if !self.data_dir.is_absolute() {
            return bad("data_dir must be absolute");
        }
        if self.instance_id.is_empty() || self.instance_id.len() > 128 || !self.instance_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return bad("instance_id must be 1..=128 of [A-Za-z0-9_-]");
        }
        if self.startup_timeout.is_zero() || self.shutdown_timeout.is_zero() {
            return bad("timeouts must be non-zero");
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadyRecord {
    #[serde(rename = "type")]
    record_type: String,
    protocol_version: u32,
    origin: String,
    instance_id: String,
    pid: u32,
    api_version: u32,
    native_build: String,
}

/// A running service. Dropping it shuts the service down (stdin closes; then a kill).
#[derive(Debug)]
pub struct RunningService {
    child: Child,
    stdin: Option<ChildStdin>,
    origin: String,
    token: SessionToken,
    native_build: String,
    shutdown_timeout: Duration,
}

impl RunningService {
    /// `http://127.0.0.1:PORT`, always loopback.
    pub fn origin(&self) -> &str {
        &self.origin
    }
    /// The bearer token every request except `/health` needs.
    pub fn token(&self) -> &SessionToken {
        &self.token
    }
    pub fn native_build(&self) -> &str {
        &self.native_build
    }
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
    /// `Ok(true)` while the process is alive.
    pub fn is_alive(&mut self) -> Result<bool, SupervisorError> {
        self.child.try_wait().map(|s| s.is_none()).map_err(|e| SupervisorError::System(e.to_string()))
    }

    /// Egress enforcement (AC-10): every socket the service holds must be loopback-only. On a
    /// violation the service is killed and the socket is named in the error. A `/proc` that
    /// cannot be read is an error as well, never a pass.
    pub fn enforce_egress(&mut self) -> Result<(), SupervisorError> {
        let found = egress::socket_violations(self.child.id()).map_err(|e| SupervisorError::System(format!("egress check: {e}")))?;
        let Some(first) = found.first() else { return Ok(()) };
        let what = format!("{} {} -> {}", first.protocol, first.local, first.remote);
        let _ = self.child.kill();
        let _ = self.child.wait();
        Err(SupervisorError::EgressViolation(what))
    }

    /// Orderly shutdown: the shutdown command, then stdin EOF, then a bounded wait, then a kill.
    /// Returns `true` if the service stopped by itself within the timeout.
    pub fn shutdown(&mut self) -> bool {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(b"{\"type\":\"shutdown\"}\n");
            let _ = stdin.flush();
        }
        let deadline = Instant::now() + self.shutdown_timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return true,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                _ => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        false
    }
}

impl Drop for RunningService {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            self.shutdown();
        }
    }
}

fn free_loopback_port() -> Result<u16, SupervisorError> {
    let l = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).map_err(|e| SupervisorError::System(e.to_string()))?;
    l.local_addr().map(|a| a.port()).map_err(|e| SupervisorError::System(e.to_string()))
}

/// Starts the service at `binary` (normally `<installation>/bin/magnitude-inference`).
pub fn start(binary: &std::path::Path, config: &SupervisorConfig) -> Result<RunningService, SupervisorError> {
    config.validate()?;
    if !binary.is_absolute() {
        return Err(SupervisorError::Config("binary must be an absolute path".into()));
    }
    let store = config.data_dir.join("models-unused");
    let cache = config.data_dir.join("cache");
    for d in [&config.data_dir, &store, &cache] {
        std::fs::create_dir_all(d).map_err(|e| SupervisorError::System(format!("{}: {e}", d.display())))?;
    }
    let token = SessionToken::generate()?;
    let port = free_loopback_port()?;
    let expected_origin = format!("http://127.0.0.1:{port}");

    let mut command = Command::new(binary);
    command
        .arg("serve")
        .args(["--bind", &format!("127.0.0.1:{port}")])
        .args(["--instance-id", &config.instance_id])
        .arg("--exit-on-stdin-eof")
        .arg("--installation")
        .arg(&config.installation)
        .arg("--model-store")
        .arg(&store)
        .arg("--cache-root")
        .arg(&cache)
        // A clean environment: no proxy, no credentials, no telemetry switches (S3).
        .env_clear()
        .env("MAGNITUDE_ICN_AUTH_TOKEN", token.expose())
        .env("HOME", &config.data_dir)
        .env("LD_LIBRARY_PATH", "")
        .env("RUST_BACKTRACE", "0")
        .envs(config.gpus.iter().flat_map(GpuAllowance::env))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // The service requires to lead its own process group.
        .process_group(0);
    let mut child = command.spawn().map_err(|e| SupervisorError::Spawn(format!("{}: {e}", binary.display())))?;

    let stdin = child.stdin.take();
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        return Err(SupervisorError::Spawn("no stdout pipe".into()));
    };
    let (tx, rx) = mpsc::channel::<Option<String>>();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            // A bounded read per line keeps a hostile child from growing memory.
            match reader.by_ref_take(MAX_READY_LINE_BYTES).read_line(&mut line) {
                Ok(0) | Err(_) => {
                    let _ = tx.send(None);
                    return;
                }
                Ok(_) => {
                    if line.starts_with(READY_PREFIX) {
                        let _ = tx.send(Some(line));
                        return;
                    }
                }
            }
        }
    });

    let fail = |child: &mut Child, e: SupervisorError| {
        let _ = child.kill();
        let _ = child.wait();
        Err(e)
    };
    let line = match rx.recv_timeout(config.startup_timeout) {
        Ok(Some(l)) => l,
        Ok(None) => {
            let status = child.wait().map(|s| s.to_string()).unwrap_or_else(|e| e.to_string());
            return Err(SupervisorError::ExitedEarly(status));
        }
        Err(_) => return fail(&mut child, SupervisorError::StartupTimeout),
    };
    let json = line.trim_end().strip_prefix(READY_PREFIX).unwrap_or("");
    let record: ReadyRecord = match serde_json::from_str(json) {
        Ok(r) => r,
        Err(e) => return fail(&mut child, SupervisorError::BadReadyRecord(e.to_string())),
    };
    let checks = [
        (record.record_type == "icn_ready", "type"),
        (record.protocol_version == 1, "protocolVersion"),
        (record.origin == expected_origin, "origin (must be our loopback address)"),
        (record.instance_id == config.instance_id, "instanceId"),
        (record.pid == child.id(), "pid (must be our child)"),
        (record.api_version == SUPPORTED_API_VERSION, "apiVersion"),
        (!record.native_build.is_empty(), "nativeBuild"),
    ];
    if let Some((_, what)) = checks.iter().find(|(ok, _)| !ok) {
        return fail(&mut child, SupervisorError::BadReadyRecord((*what).into()));
    }
    Ok(RunningService { child, stdin, origin: record.origin, token, native_build: record.native_build, shutdown_timeout: config.shutdown_timeout })
}

trait ByRefTake {
    fn by_ref_take(&mut self, limit: usize) -> std::io::Take<&mut Self>
    where
        Self: Sized;
}
impl<R: std::io::Read> ByRefTake for BufReader<R> {
    fn by_ref_take(&mut self, limit: usize) -> std::io::Take<&mut Self> {
        std::io::Read::take(self, limit as u64)
    }
}
