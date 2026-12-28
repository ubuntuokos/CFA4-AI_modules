//! The real engine: a llama.cpp-family `llama-server` started as a child process that listens on
//! a Unix socket in a private (0700) directory and wants a random API key. The worker is its only
//! client. The key goes through the environment (`LLAMA_API_KEY`), not the command line; the
//! child gets a minimal environment; it is killed and its directory removed when the model is
//! dropped. With a [`LlamaServerConfig::launcher`] the child is confined before it reads the model
//! (see [`crate::confine`]): no network, one model file, its private socket directory.

use std::collections::VecDeque;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cfa4_ai_protocol::Device;
use serde_json::Value;

use crate::confine::{self, EnginePaths};
use crate::http::{self, HttpError, MAX_ERROR_BODY, Next};
use crate::{Backend, Chunk, Finish, GenError, LoadError, Model};

/// How the engine process is started.
#[derive(Debug, Clone)]
pub struct LlamaServerConfig {
    /// Absolute path of the `llama-server` binary (never searched on `PATH`).
    pub binary: PathBuf,
    /// The worker's own program, used as the confining launcher. `None` starts the engine
    /// unconfined and is only for tests with a script engine; the worker always sets it.
    pub launcher: Option<PathBuf>,
    /// Directory for the private socket directory (for example `$XDG_RUNTIME_DIR`).
    pub runtime_dir: PathBuf,
    /// CPU threads; the host's reservation decides, not this worker.
    pub threads: u32,
    /// Context size in tokens.
    pub context: u32,
    /// How long the engine may take to load and answer `/health`.
    pub load_timeout: Duration,
}

/// Starts [`LlamaServerModel`]s.
pub struct LlamaServerBackend {
    pub config: LlamaServerConfig,
}

impl LlamaServerBackend {
    #[must_use]
    pub fn new(config: LlamaServerConfig) -> Self {
        Self { config }
    }
}

/// Last bytes of the child's stderr, for classifying its death.
#[derive(Default, Clone)]
struct Tail(Arc<Mutex<VecDeque<u8>>>);

impl Tail {
    fn push(&self, bytes: &[u8]) {
        let mut g = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.extend(bytes.iter().copied());
        while g.len() > 8192 {
            g.pop_front();
        }
    }

    fn text(&self) -> String {
        let g = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        String::from_utf8_lossy(&g.iter().copied().collect::<Vec<u8>>()).into_owned()
    }
}

/// A running engine.
pub struct LlamaServerModel {
    child: Child,
    dir: PathBuf,
    socket: PathBuf,
    key: String,
    stderr: Tail,
}

fn random_hex() -> Result<String, std::io::Error> {
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The instruction-set path the CPU kernels can take, `None` without AVX2.
#[must_use]
pub fn cpu_path() -> Option<&'static str> {
    cpu_path_from(
        std::arch::is_x86_feature_detected!("avx2"),
        std::arch::is_x86_feature_detected!("avx512f") && std::arch::is_x86_feature_detected!("avx512bw") && std::arch::is_x86_feature_detected!("avx512vl"),
    )
}

fn cpu_path_from(avx2: bool, avx512: bool) -> Option<&'static str> {
    match (avx2, avx512) {
        (false, _) => None,
        (true, true) => Some("AVX-512"),
        (true, false) => Some("AVX2"),
    }
}

fn find_gguf(dir: &Path) -> Result<PathBuf, LoadError> {
    let entries = fs::read_dir(dir).map_err(|e| LoadError::Missing(format!("cannot read the model folder {}: {e}", dir.display())))?;
    let mut found: Vec<PathBuf> =
        entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gguf")) && p.is_file()).collect();
    found.sort();
    match found.len() {
        0 => Err(LoadError::Missing(format!("no .gguf model in {}", dir.display()))),
        1 => found.pop().ok_or_else(|| LoadError::Missing("no .gguf model".into())),
        n => Err(LoadError::Invalid(format!("{n} .gguf files in {}: the model folder must hold exactly one", dir.display()))),
    }
}

impl Backend for LlamaServerBackend {
    fn load(&self, weights_dir: &Path, device: Device, abort: &dyn Fn() -> bool) -> Result<Box<dyn Model>, LoadError> {
        let c = &self.config;
        if !c.binary.is_absolute() || !c.binary.is_file() {
            return Err(LoadError::Unsupported(format!("the engine binary {} is not an absolute path to a file", c.binary.display())));
        }
        if !weights_dir.is_absolute() {
            return Err(LoadError::Invalid("`weights_dir` must be an absolute path".into()));
        }
        // resolved, so the sandbox rule names the file that is really read
        let model = find_gguf(weights_dir)?;
        let model = fs::canonicalize(&model).map_err(|e| LoadError::Missing(format!("cannot read {}: {e}", model.display())))?;
        if device == Device::Cpu && cpu_path().is_none() {
            return Err(LoadError::Unsupported("this processor has no AVX2: the local language model needs it".into()));
        }
        let key = random_hex().map_err(|e| LoadError::Failed(format!("no random numbers: {e}")))?;
        let dir = c.runtime_dir.join(format!("cfa4-llm-{}-{}", std::process::id(), random_hex().map_err(|e| LoadError::Failed(e.to_string()))?));
        fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|e| LoadError::Failed(format!("cannot create {}: {e}", dir.display())))?;
        let socket = dir.join("engine.sock");
        let (gpu_layers, visible) = match device {
            Device::Cpu => ("0", String::new()),
            Device::Gpu(i) => ("999", i.to_string()),
        };
        let gpu = matches!(device, Device::Gpu(_));
        let mut cmd = match &c.launcher {
            Some(launcher) => {
                let mut cmd = Command::new(launcher);
                cmd.args(confine::launcher_args(&EnginePaths { model: model.clone(), socket_dir: dir.clone(), binary: c.binary.clone(), gpu }));
                cmd
            }
            None => Command::new(&c.binary),
        };
        cmd.arg("-m").arg(&model);
        cmd.arg("--host").arg(&socket);
        cmd.args(["--no-webui", "-ngl", gpu_layers]);
        cmd.args(["-c", &c.context.to_string(), "-t", &c.threads.to_string()]);
        // no host-memory prompt cache (the engine's default may take 8 GiB)
        cmd.args(["--cache-ram", "0"]);
        cmd.env_clear().env("LLAMA_API_KEY", &key).env("CUDA_VISIBLE_DEVICES", visible);
        // the OpenSet patches resume earlier conversations by default: keep no such state
        cmd.env("LLAMA_RESUME", "0");
        // the engine's OpenMP threads sleep while they wait: spinning, a busy machine took 8 threads from
        // about 5.5 tokens per second to 0.5 (measured on the reference machine with 4 busy processes)
        cmd.env("OMP_WAIT_POLICY", "PASSIVE");
        if let Some(v) = std::env::var_os("LD_LIBRARY_PATH") {
            cmd.env("LD_LIBRARY_PATH", v);
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = match cmd.spawn() {
            Ok(ch) => ch,
            Err(e) => {
                let _ = fs::remove_dir_all(&dir);
                return Err(LoadError::Failed(format!("cannot start the engine: {e}")));
            }
        };
        let stderr = Tail::default();
        if let Some(mut pipe) = child.stderr.take() {
            let tail = stderr.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 2048];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    tail.push(buf.get(..n).unwrap_or(&[]));
                }
            });
        }
        let mut m = LlamaServerModel { child, dir, socket, key, stderr };
        m.wait_ready(c.load_timeout, abort)?;
        Ok(Box::new(m))
    }
}

fn looks_like_oom(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    ["out of memory", "failed to allocate", "cudamalloc failed", "bad_alloc", "cannot allocate memory"].iter().any(|k| t.contains(k))
}

impl LlamaServerModel {
    /// If the engine has exited, says how (out of memory or crash).
    fn exited(&mut self) -> Option<GenError> {
        let status = self.child.try_wait().ok().flatten()?;
        // Give the stderr reader a moment to drain the last lines.
        std::thread::sleep(Duration::from_millis(50));
        let tail = self.stderr.text();
        let last: String = tail.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" | ");
        if status.signal() == Some(9) || looks_like_oom(&tail) {
            return Some(GenError::Oom(format!("the engine ran out of memory ({status}); {last}")));
        }
        Some(GenError::Crash(format!("the engine exited ({status}); {last}")))
    }

    /// Like [`Self::exited`], but gives a dying engine a moment to be reaped first: a broken
    /// connection is seen before the exit status is.
    fn exited_soon(&mut self) -> Option<GenError> {
        for _ in 0..20 {
            if let Some(e) = self.exited() {
                return Some(e);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    fn connect(&self) -> Result<UnixStream, std::io::Error> {
        let s = UnixStream::connect(&self.socket)?;
        s.set_read_timeout(Some(Duration::from_millis(100)))?;
        s.set_write_timeout(Some(Duration::from_secs(30)))?;
        Ok(s)
    }

    fn wait_ready(&mut self, timeout: Duration, abort: &dyn Fn() -> bool) -> Result<(), LoadError> {
        let deadline = Instant::now() + timeout;
        let fail = |m: &mut Self, e: LoadError| {
            m.stop();
            e
        };
        loop {
            if abort() {
                return Err(fail(self, LoadError::Aborted));
            }
            if let Some(e) = self.exited() {
                return Err(fail(
                    self,
                    match e {
                        GenError::Oom(m) => LoadError::Oom(m),
                        GenError::Crash(m) | GenError::Model(m) => LoadError::Crash(m),
                        GenError::Cancelled | GenError::Timeout => LoadError::Failed("the engine stopped".into()),
                    },
                ));
            }
            if Instant::now() >= deadline {
                return Err(fail(self, LoadError::Failed(format!("the engine was not ready within {} s", timeout.as_secs()))));
            }
            if let Ok(mut s) = self.connect()
                && http::send_request(&mut s, "GET", "/health", &self.key, None).is_ok()
                && let Ok(mut resp) = http::read_head(&mut s, &mut || Instant::now() < deadline && !abort())
            {
                if resp.status == 200 {
                    return Ok(());
                }
                let _ = resp.next_line();
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Drop for LlamaServerModel {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Model for LlamaServerModel {
    fn generate(&mut self, body: &Value, deadline: Instant, sink: &mut dyn FnMut(Chunk<'_>) -> bool) -> Result<Finish, GenError> {
        let payload = serde_json::to_vec(body).map_err(|e| GenError::Model(e.to_string()))?;
        let broken = |m: &mut Self, e: HttpError| m.exited_soon().unwrap_or_else(|| GenError::Crash(format!("connection to the engine failed: {e}")));
        let mut stream = match self.connect() {
            Ok(s) => s,
            Err(e) => return Err(self.exited_soon().unwrap_or_else(|| GenError::Crash(format!("cannot reach the engine: {e}")))),
        };
        if let Err(e) = http::send_request(&mut stream, "POST", "/v1/chat/completions", &self.key, Some(&payload)) {
            return Err(broken(self, e));
        }
        let mut stop: Option<GenError> = None;
        let mut resp = {
            let mut waiting = || {
                if Instant::now() >= deadline {
                    stop = Some(GenError::Timeout);
                    return false;
                }
                if !sink(Chunk::Tick) {
                    stop = Some(GenError::Cancelled);
                    return false;
                }
                true
            };
            match http::read_head(&mut stream, &mut waiting) {
                Ok(r) => r,
                Err(e) => return Err(stop.unwrap_or_else(|| broken(self, e))),
            }
        };
        if resp.status != 200 {
            let mut text = String::new();
            while text.len() < MAX_ERROR_BODY {
                match resp.next_line() {
                    Ok(Next::Line(l)) => text.push_str(&l),
                    Ok(Next::Tick) => {}
                    Ok(Next::End) | Err(_) => break,
                }
            }
            let message =
                serde_json::from_str::<Value>(&text).ok().and_then(|v| v.pointer("/error/message").and_then(Value::as_str).map(str::to_string)).unwrap_or(text);
            let message = format!("the engine answered {}: {message}", resp.status);
            return Err(if looks_like_oom(&message) { GenError::Oom(message) } else { GenError::Model(message) });
        }
        let (mut reason, mut prompt_tokens, mut completion_tokens) = (None::<String>, None, None);
        let mut done = false;
        loop {
            if Instant::now() >= deadline {
                return Err(GenError::Timeout);
            }
            match resp.next_line() {
                Ok(Next::Tick) => {
                    if !sink(Chunk::Tick) {
                        return Err(GenError::Cancelled);
                    }
                }
                Ok(Next::End) => break,
                Ok(Next::Line(line)) => {
                    let Some(data) = line.strip_prefix("data:").map(str::trim) else { continue };
                    if data == "[DONE]" {
                        done = true;
                        break;
                    }
                    let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
                    if let Some(msg) = v.pointer("/error/message").and_then(Value::as_str) {
                        return Err(if looks_like_oom(msg) { GenError::Oom(msg.to_string()) } else { GenError::Model(msg.to_string()) });
                    }
                    if let Some(r) = v.pointer("/choices/0/finish_reason").and_then(Value::as_str) {
                        reason = Some(r.to_string());
                    }
                    if let Some(u) = v.get("usage") {
                        prompt_tokens = u.get("prompt_tokens").and_then(Value::as_u64).or(prompt_tokens);
                        completion_tokens = u.get("completion_tokens").and_then(Value::as_u64).or(completion_tokens);
                    }
                    if let Some(t) = v.pointer("/choices/0/delta/reasoning_content").and_then(Value::as_str)
                        && !t.is_empty()
                        && !sink(Chunk::Reasoning(t))
                    {
                        return Err(GenError::Cancelled);
                    }
                    if let Some(t) = v.pointer("/choices/0/delta/content").and_then(Value::as_str)
                        && !t.is_empty()
                        && !sink(Chunk::Answer(t))
                    {
                        return Err(GenError::Cancelled);
                    }
                }
                Err(e) => {
                    return Err(match e {
                        HttpError::Io(ref io) if io.kind() == ErrorKind::Interrupted => GenError::Cancelled,
                        e => broken(self, e),
                    });
                }
            }
        }
        match reason {
            Some(reason) => Ok(Finish { reason, prompt_tokens, completion_tokens }),
            // The stream ended without a finish reason: the engine died or dropped the request.
            None if done => Ok(Finish { reason: "stop".into(), prompt_tokens, completion_tokens }),
            None => Err(self.exited_soon().unwrap_or_else(|| GenError::Crash("the engine closed the stream before the end".into()))),
        }
    }

    fn rss_mb(&self) -> Option<u64> {
        let status = fs::read_to_string(format!("/proc/{}/status", self.child.id())).ok()?;
        let kb: u64 = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?.split_whitespace().next()?.parse().ok()?;
        Some(kb / 1024)
    }
}

#[cfg(test)]
mod tests {
    use super::cpu_path_from;

    #[test]
    fn a_processor_without_avx2_has_no_path() {
        assert_eq!(cpu_path_from(false, false), None);
        assert_eq!(cpu_path_from(false, true), None);
        assert_eq!(cpu_path_from(true, false), Some("AVX2"));
        assert_eq!(cpu_path_from(true, true), Some("AVX-512"));
    }
}
