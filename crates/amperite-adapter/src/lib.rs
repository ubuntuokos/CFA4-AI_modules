//! Transport to the optional external Amperite service (`basalt serve`),
//! CFA4-AMPERITE-INTEGRATION-001 SZ4b.
//!
//! The user builds Amperite locally (D15). This crate only starts that executable under the
//! generic [`BackendSupervisor`] and talks to it on `127.0.0.1` with a private API key.

mod factory;
mod http;
mod runtime;

pub use factory::{AmperiteFactory, eligible, pin};
pub use runtime::{AmperiteRuntime, PROVIDER_ID};

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use cfa4_runtime_supervisor::backend::{
    ArgValue, BackendArgument, BackendIdentity, BackendLaunch, BackendSpec, BackendSupervisor, HealthState, ManagedBackend, ReadyFormat, RestartPolicy,
};
use cfa4_runtime_supervisor::{SessionToken, SupervisorError};
use serde_json::Value;

/// The service's own ready line. It is printed before the model check, and `/health` answers
/// `200` already while the model loads, so readiness needs `loaded` from `/health`.
const READY_PREFIX: &str = "[server] ready";

#[derive(Debug, thiserror::Error)]
pub enum AmperiteError {
    #[error(transparent)]
    Supervisor(#[from] SupervisorError),
    #[error("cannot reach the Amperite service: {0}")]
    Transport(String),
    #[error("unexpected answer from the Amperite service: {0}")]
    Protocol(String),
    #[error("the Amperite service refused the request (HTTP {0})")]
    Refused(u16),
    #[error("the Amperite service did not answer in time")]
    Timeout,
    #[error("cancelled")]
    Cancelled,
    #[error("the Amperite service is not running (status {0})")]
    Exited(String),
    #[error("the Amperite service could not load the model: {0}")]
    LoadFailed(String),
}

/// What to start. Every path must be absolute.
#[derive(Debug, Clone)]
pub struct AmperiteConfig {
    /// The locally built `basalt` executable.
    pub executable: PathBuf,
    /// Version lines `basalt --version` may print.
    pub allowed_versions: Vec<String>,
    /// The user's `.basalt` model file.
    pub model: PathBuf,
    /// Private directory: `HOME` of the service and home of the API key file.
    pub data_dir: PathBuf,
    /// The GPUs the service may see (`CUDA_VISIBLE_DEVICES`); at least one.
    pub gpu_ids: Vec<String>,
    /// Bound for the ready line and, separately, for the model being loaded.
    pub startup_timeout: Duration,
    /// The engine needs up to 20 s to stop by itself, more with a disk cache.
    pub shutdown_timeout: Duration,
}

/// A running, healthy service. Dropping it stops the process and removes the key file.
pub struct Amperite {
    backend: ManagedBackend,
    token: SessionToken,
    key_file: KeyFile,
    port: u16,
}

/// Removes the key file when the session ends, also on a failed start.
struct KeyFile(PathBuf);

impl Drop for KeyFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn write_key(config: &AmperiteConfig, token: &SessionToken) -> Result<KeyFile, AmperiteError> {
    let system = |e: std::io::Error| AmperiteError::Supervisor(SupervisorError::System(format!("API key file: {e}")));
    if !config.data_dir.is_absolute() {
        return Err(SupervisorError::Config("data_dir must be an absolute path".into()).into());
    }
    fs::create_dir_all(&config.data_dir).map_err(system)?;
    let path = config.data_dir.join("api-key");
    match fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(system(e)),
        _ => {}
    }
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).map_err(system)?;
    let key = KeyFile(path);
    writeln!(file, "{}", token.expose()).map_err(system)?;
    Ok(key)
}

fn spec(config: &AmperiteConfig) -> BackendSpec {
    let argument = |flag: &str, value: ArgValue| BackendArgument { flag: flag.into(), value: Some(value) };
    BackendSpec {
        provider_id: "amperite".into(),
        executable: config.executable.clone(),
        allowed_versions: config.allowed_versions.clone(),
        version_args: vec!["--version".into()],
        subcommand: Some("serve".into()),
        stop_with_sigterm: true,
        arguments: vec![
            argument("--model", ArgValue::ModelPath),
            argument("--host", ArgValue::LoopbackHost),
            argument("--port", ArgValue::Port),
            argument("--api-key-file", ArgValue::ApiKeyFile),
        ],
        ready_prefix: READY_PREFIX.into(),
        ready_format: ReadyFormat::Line,
        environment: BTreeMap::from([("PYTHONUNBUFFERED".into(), "1".into())]),
        gpu_env_var: Some("CUDA_VISIBLE_DEVICES".into()),
        shutdown_command: None,
        startup_timeout: config.startup_timeout,
        shutdown_timeout: config.shutdown_timeout,
        declared_build_id: None,
    }
}

impl Amperite {
    /// Starts the service and waits until its model is loaded, or `cancel` is set.
    pub fn start(config: &AmperiteConfig, cancel: &AtomicBool) -> Result<Self, AmperiteError> {
        if config.gpu_ids.is_empty() {
            return Err(SupervisorError::Config("at least one GPU must be selected".into()).into());
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(AmperiteError::Cancelled);
        }
        let token = SessionToken::generate()?;
        let key_file = write_key(config, &token)?;
        let launch = BackendLaunch {
            data_dir: config.data_dir.clone(),
            config_path: None,
            model_path: Some(config.model.clone()),
            api_key_file: Some(key_file.0.clone()),
            gpu_ids: config.gpu_ids.clone(),
        };
        let backend = BackendSupervisor::new(spec(config), launch, RestartPolicy::default())?.start()?;
        let port = backend
            .identity()
            .arguments
            .iter()
            .skip_while(|a| *a != "--port")
            .nth(1)
            .and_then(|p| p.parse::<u16>().ok())
            .ok_or_else(|| AmperiteError::Protocol("no port in the launch arguments".into()))?;
        let mut service = Self { backend, token, key_file, port };
        let deadline = Instant::now().checked_add(config.startup_timeout).ok_or_else(|| SupervisorError::Config("startup_timeout is too large".into()))?;
        loop {
            if let Err(e) = service.check_alive() {
                return Err(service.load_error().unwrap_or(e));
            }
            match service.health(Duration::from_secs(2), cancel) {
                Ok(h) if h["loaded"] == true && h["loading"] != true => return Ok(service),
                Ok(_) => {}
                // 503 while the model is being registered, refused while the socket comes up
                Err(AmperiteError::Refused(503) | AmperiteError::Transport(_) | AmperiteError::Timeout) => {}
                Err(e) => return Err(e),
            }
            if Instant::now() >= deadline {
                return Err(SupervisorError::HealthTimeout("/health did not report a loaded model".into()).into());
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// What the service itself said about a failed load (on stdout or stderr), if anything.
    fn load_error(&self) -> Option<AmperiteError> {
        // the log readers may still be draining the pipes of the process that just ended
        thread::sleep(Duration::from_millis(200));
        let said: Vec<String> = self.backend.logs().into_iter().filter(|l| l.text.starts_with("[server] error:")).map(|l| l.text).collect();
        (!said.is_empty()).then(|| AmperiteError::LoadFailed(said.join("\n")))
    }

    fn check_alive(&mut self) -> Result<(), AmperiteError> {
        match self.backend.health()? {
            HealthState::Healthy => Ok(()),
            HealthState::Exited(status) => Err(AmperiteError::Exited(status)),
        }
    }

    fn json(&mut self, method: &str, path: &str, body: Option<&Value>, key: bool, timeout: Duration, cancel: &AtomicBool) -> Result<Value, AmperiteError> {
        self.check_alive()?;
        let body = body.map(|b| b.to_string().into_bytes());
        let bearer = key.then(|| self.token.expose());
        let response = match http::request(self.port, method, path, bearer, body.as_deref(), timeout, &|| cancel.load(Ordering::SeqCst)) {
            // a crash during the request is reported as such
            Err(e @ (AmperiteError::Transport(_) | AmperiteError::Protocol(_))) => {
                self.backend.wait_for_exit(Duration::from_millis(200))?.map_or(Err(e), |s| Err(AmperiteError::Exited(s)))?
            }
            other => other?,
        };
        if response.status != 200 {
            return Err(AmperiteError::Refused(response.status));
        }
        serde_json::from_slice(&response.body).map_err(|e| AmperiteError::Protocol(format!("not JSON: {e}")))
    }

    /// `GET /health` (the service asks no key for it, so none is sent).
    pub fn health(&mut self, timeout: Duration, cancel: &AtomicBool) -> Result<Value, AmperiteError> {
        self.json("GET", "/health", None, false, timeout, cancel)
    }

    /// `GET /v1/models`.
    pub fn models(&mut self, timeout: Duration, cancel: &AtomicBool) -> Result<Value, AmperiteError> {
        self.json("GET", "/v1/models", None, true, timeout, cancel)
    }

    /// `POST` of a JSON body to an authenticated endpoint such as `/v1/load`.
    pub fn post(&mut self, path: &str, body: &Value, timeout: Duration, cancel: &AtomicBool) -> Result<Value, AmperiteError> {
        self.json("POST", path, Some(body), true, timeout, cancel)
    }

    /// Port and API key, for requests that must not hold `&mut self` while they run.
    fn endpoint(&self) -> (u16, String) {
        (self.port, self.token.expose().to_string())
    }

    /// The loopback port of this session.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Version, executable and argument vector of the running service (the key is not in it).
    #[must_use]
    pub fn identity(&self) -> &BackendIdentity {
        self.backend.identity()
    }

    /// Stops the service; `true` when it ended by itself within the shutdown timeout.
    pub fn stop(mut self) -> bool {
        let graceful = self.backend.shutdown();
        drop(self.key_file);
        graceful
    }
}
