//! Supervision of the ComfyUI process (R2.5): a scrubbed environment, a random loopback port and
//! token, a readiness check that proves the token is enforced, crash reporting and bounded restarts.
//! A dead or misbehaving ComfyUI is an error value, never a CFA4 crash.

use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::os::unix::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::config;
use crate::error::{ComfyError, io};
use crate::install::Layout;
use crate::nodes::NodeList;

const POLL: Duration = Duration::from_millis(100);
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);

/// How to run one pinned install.
#[derive(Debug, Clone)]
pub struct StartSpec {
    pub layout: Layout,
    pub tag: String,
    /// The Python of the locked environment.
    pub python: PathBuf,
    pub reserve_vram_gb: Option<u32>,
    pub ready_timeout: Duration,
    /// How often a crashed process may be started again.
    pub max_restarts: u32,
}

/// Where a running ComfyUI listens. The token is a secret: `Debug` does not print it.
#[derive(Clone)]
pub struct Endpoint {
    pub port: u16,
    token: String,
}

impl Endpoint {
    pub fn authorization(&self) -> String {
        format!("Bearer {}", self.token)
    }
}

impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Endpoint(127.0.0.1:{})", self.port)
    }
}

/// What [`Supervisor::check`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    Running,
    /// It ended by itself and was started again; the port and token changed.
    Restarted(String),
}

/// A running, supervised ComfyUI. Dropping it stops the process.
#[derive(Debug)]
pub struct Supervisor {
    spec: StartSpec,
    child: Child,
    endpoint: Endpoint,
    restarts: u32,
}

impl Supervisor {
    /// Starts ComfyUI and returns only once it answers with the token and refuses without it.
    pub fn start(spec: StartSpec) -> Result<Self, ComfyError> {
        let (child, endpoint) = catch_unwind(AssertUnwindSafe(|| launch(&spec))).map_err(|_| ComfyError::Process("start failed".into()))??;
        Ok(Self { spec, child, endpoint, restarts: 0 })
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Restarts a crashed process, up to the limit.
    pub fn check(&mut self) -> Result<Health, ComfyError> {
        let status = match self.child.try_wait().map_err(io)? {
            None => return Ok(Health::Running),
            Some(status) => status.to_string(),
        };
        if self.restarts >= self.spec.max_restarts {
            return Err(ComfyError::Process(format!("ComfyUI ended ({status}) and the restart limit is reached")));
        }
        self.restarts = self.restarts.saturating_add(1);
        let (child, endpoint) = launch(&self.spec)?;
        self.child = child;
        self.endpoint = endpoint;
        Ok(Health::Restarted(status))
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 32 random bytes as hex.
fn new_token() -> Result<String, ComfyError> {
    let mut bytes = [0u8; 32];
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).map_err(io)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A free loopback port chosen by the kernel. Another process may take it before ComfyUI binds;
/// then the readiness check fails, because that process does not know the token.
fn free_port() -> Result<u16, ComfyError> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(io)?;
    Ok(listener.local_addr().map_err(io)?.port())
}

/// The HTTP status of `GET /system_stats`, or `None` while nothing answers.
fn status_of(port: u16, authorization: Option<&str>) -> Option<u16> {
    let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port).into();
    let mut stream = TcpStream::connect_timeout(&addr, HTTP_TIMEOUT).ok()?;
    stream.set_read_timeout(Some(HTTP_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(HTTP_TIMEOUT)).ok()?;
    let auth = authorization.map(|a| format!("Authorization: {a}\r\n")).unwrap_or_default();
    write!(stream, "GET /system_stats HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Connection: close\r\n\r\n").ok()?;
    // "HTTP/1.1 200" is all that is needed; nothing else of the answer is read.
    let mut head = [0u8; 12];
    stream.read_exact(&mut head).ok()?;
    std::str::from_utf8(head.get(9..12)?).ok()?.parse().ok()
}

fn launch(spec: &StartSpec) -> Result<(Child, Endpoint), ComfyError> {
    for dir in ["user", "temp", "input", "output"] {
        fs::create_dir_all(spec.layout.run_dir(dir)).map_err(io)?;
    }
    let token = new_token()?;
    let port = free_port()?;
    let log = fs::File::create(spec.layout.log_file()).map_err(io)?;
    // Checked at every start: a changed custom node is not loaded.
    let list = NodeList::shipped()?;
    let nodes: Vec<&str> = list.verified(&spec.layout).iter().map(|n| n.name.as_str()).collect();
    let mut command = Command::new(&spec.python);
    command
        .args(config::start_args(&spec.layout, &spec.tag, port, spec.reserve_vram_gb, &nodes))
        // Nothing of CFA4's environment (secrets, proxies) reaches ComfyUI.
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("HOME", spec.layout.run_dir("user"))
        .env("HF_HUB_OFFLINE", "1")
        .env("TRANSFORMERS_OFFLINE", "1")
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env(config::TOKEN_ENV, &token)
        .current_dir(spec.layout.app_dir(&spec.tag))
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone().map_err(io)?))
        .stderr(Stdio::from(log));
    let mut child = command.spawn().map_err(|e| ComfyError::Process(format!("cannot start ComfyUI: {e}")))?;
    let endpoint = Endpoint { port, token };
    match wait_ready(&mut child, &endpoint, spec.ready_timeout) {
        Ok(()) => Ok((child, endpoint)),
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
    }
}

fn wait_ready(child: &mut Child, endpoint: &Endpoint, timeout: Duration) -> Result<(), ComfyError> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(io)? {
            return Err(ComfyError::Process(format!("ComfyUI ended before it was ready ({status})")));
        }
        if let Some(without) = status_of(endpoint.port, None) {
            if without != 401 {
                return Err(ComfyError::Process("ComfyUI answers without the token; it was stopped".into()));
            }
            if status_of(endpoint.port, Some(&endpoint.authorization())) == Some(200) {
                return Ok(());
            }
        }
        if started.elapsed() >= timeout {
            return Err(ComfyError::Process("ComfyUI did not become ready in time".into()));
        }
        sleep(POLL);
    }
}
