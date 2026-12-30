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

use cfa4_ai_models::{Verdict, gguf};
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
    /// The engine built with Vulkan, for any vendor's card. `None`: a GPU load starts `binary` for CUDA.
    pub gpu_binary: Option<PathBuf>,
    /// The host's `GGML_VK_VISIBLE_DEVICES`: which cards this worker may use.
    pub vulkan_visible: Option<String>,
    /// Directory for the private socket directory (for example `$XDG_RUNTIME_DIR`).
    pub runtime_dir: PathBuf,
    /// CPU threads; the host's reservation decides, not this worker.
    pub threads: u32,
    /// Context size in tokens.
    pub context: u32,
    /// How long the engine may take to load and answer `/health`.
    pub load_timeout: Duration,
}

/// Where one engine process computes.
#[derive(Debug, Clone, Copy)]
enum Target {
    Cpu,
    /// The host's number of the card, for a CUDA build of the engine.
    Cuda(u8),
    /// The card's Vulkan number.
    Vulkan(u32),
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

/// The last check before the engine reads the file: content that attacks the reader, or that is
/// not GGUF at all, is never loaded. The import already quarantines everything else that is not
/// clean (with the user's per-hash approval for suspicious files), so those are not judged again.
fn inspect(model: &Path) -> Result<(), LoadError> {
    let report = gguf::inspect(model).map_err(|e| LoadError::Missing(format!("cannot read {}: {e}", model.display())))?;
    if matches!(report.verdict, Verdict::Malicious | Verdict::Error) {
        let why: Vec<&str> = report.findings.iter().map(|f| f.description.as_str()).collect();
        return Err(LoadError::Invalid(format!("{} is refused: {}", model.display(), why.join("; "))));
    }
    Ok(())
}

/// `(MemTotal, MemAvailable)` in bytes from the text of `/proc/meminfo`.
fn meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        let line = text.lines().find(|l| l.starts_with(name))?;
        line.split_whitespace().nth(1)?.parse::<u64>().ok()?.checked_mul(1024)
    };
    Some((field("MemTotal:")?, field("MemAvailable:")?))
}

/// No start on unknown memory (CFA4-AGENTIC-INTELLIGENCE-001 E4): without a measured figure the
/// engine is not started, and a model larger than all of the RAM is not started on the processor.
/// A card's memory is the engine's own to fill (no `-ngl`), so only the processor is compared.
fn check_memory(text: Option<&str>, model_bytes: u64, on_cpu: bool) -> Result<(), LoadError> {
    let Some((total, _)) = text.and_then(meminfo) else {
        return Err(LoadError::Unsupported("the free memory of this computer cannot be measured: the model is not started".into()));
    };
    if on_cpu && model_bytes > total {
        return Err(LoadError::Oom(format!("the model file ({model_bytes} bytes) is larger than the memory of this computer ({total} bytes)")));
    }
    Ok(())
}

impl Backend for LlamaServerBackend {
    fn load(&self, weights_dir: &Path, device: Device, abort: &dyn Fn() -> bool) -> Result<Box<dyn Model>, LoadError> {
        let c = &self.config;
        check_binary(&c.binary)?;
        if !weights_dir.is_absolute() {
            return Err(LoadError::Invalid("`weights_dir` must be an absolute path".into()));
        }
        // resolved, so the sandbox rule names the file that is really read
        let model = find_gguf(weights_dir)?;
        let model = fs::canonicalize(&model).map_err(|e| LoadError::Missing(format!("cannot read {}: {e}", model.display())))?;
        inspect(&model)?;
        let bytes = fs::metadata(&model).map_err(|e| LoadError::Missing(format!("cannot read {}: {e}", model.display())))?.len();
        check_memory(fs::read_to_string("/proc/meminfo").ok().as_deref(), bytes, matches!(device, Device::Cpu))?;
        if cpu_path().is_none() {
            return Err(LoadError::Unsupported("this processor has no AVX2: the local language model needs it".into()));
        }
        // The host names the device, so there is no fallback: a card that cannot run the model is an error
        // the user sees, never a silent run on the processor (CFA4-DEV-OPENSET-LLM-002 D30).
        let (binary, target) = match (device, &c.gpu_binary) {
            (Device::Cpu, _) => (&c.binary, Target::Cpu),
            // Without a Vulkan engine the card is the user's own CUDA build of `binary` (MR-04).
            (Device::Gpu(i), None) => (&c.binary, Target::Cuda(i)),
            (Device::Gpu(index), Some(gpu)) => {
                check_binary(gpu)?;
                let vulkan =
                    vulkan_index(c.vulkan_visible.as_deref(), index).ok_or_else(|| LoadError::Unsupported(format!("the host made no GPU {index} visible")))?;
                (gpu, Target::Vulkan(vulkan))
            }
        };
        Ok(Box::new(self.start(binary, &model, target, abort)?))
    }
}

fn check_binary(binary: &Path) -> Result<(), LoadError> {
    if !binary.is_absolute() || !binary.is_file() {
        return Err(LoadError::Unsupported(format!("the engine binary {} is not an absolute path to a file", binary.display())));
    }
    Ok(())
}

/// The Vulkan number of the GPU the host calls `index`. `visible` is the host's `GGML_VK_VISIBLE_DEVICES`
/// list; without one the two numberings are the same.
fn vulkan_index(visible: Option<&str>, index: u8) -> Option<u32> {
    match visible {
        None => Some(u32::from(index)),
        Some(list) => list.split(',').nth(usize::from(index))?.trim().parse().ok(),
    }
}

impl LlamaServerBackend {
    fn start(&self, binary: &Path, model: &Path, target: Target, abort: &dyn Fn() -> bool) -> Result<LlamaServerModel, LoadError> {
        let c = &self.config;
        let key = random_hex().map_err(|e| LoadError::Failed(format!("no random numbers: {e}")))?;
        let dir = c.runtime_dir.join(format!("cfa4-llm-{}-{}", std::process::id(), random_hex().map_err(|e| LoadError::Failed(e.to_string()))?));
        fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|e| LoadError::Failed(format!("cannot create {}: {e}", dir.display())))?;
        let socket = dir.join("engine.sock");
        let gpu = !matches!(target, Target::Cpu);
        let mut cmd = match &c.launcher {
            Some(launcher) => {
                let mut cmd = Command::new(launcher);
                cmd.args(confine::launcher_args(&EnginePaths { model: model.to_path_buf(), socket_dir: dir.clone(), binary: binary.to_path_buf(), gpu }));
                cmd
            }
            None => Command::new(binary),
        };
        cmd.arg("-m").arg(model);
        cmd.arg("--host").arg(&socket);
        cmd.arg("--no-webui");
        match target {
            Target::Cpu => cmd.args(["-ngl", "0"]),
            Target::Cuda(_) => cmd.args(["-ngl", "999"]),
            // no `-ngl`: the engine puts as many layers on the card as its free memory holds, the rest stays
            // on the processor. Naming the device makes a missing card an error instead of a silent CPU run.
            Target::Vulkan(_) => cmd.args(["--device", "Vulkan0"]),
        };
        cmd.args(["-c", &c.context.to_string(), "-t", &c.threads.to_string()]);
        // no host-memory prompt cache (the engine's default may take 8 GiB)
        cmd.args(["--cache-ram", "0"]);
        let cuda = match target {
            Target::Cuda(index) => index.to_string(),
            Target::Cpu | Target::Vulkan(_) => String::new(),
        };
        cmd.env_clear().env("LLAMA_API_KEY", &key).env("CUDA_VISIBLE_DEVICES", cuda);
        if let Target::Vulkan(vulkan) = target {
            cmd.env("GGML_VK_VISIBLE_DEVICES", vulkan.to_string());
        }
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
        Ok(m)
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
    use super::{LoadError, check_memory, cpu_path_from, vulkan_index};

    #[test]
    fn nothing_starts_on_unknown_memory_and_too_large_a_model_is_refused_on_the_processor() {
        let info = "MemTotal:  8 kB\nMemFree: 1 kB\nMemAvailable:  4 kB\n";
        assert!(check_memory(Some(info), 8192, true).is_ok());
        assert!(matches!(check_memory(Some(info), 8193, true), Err(LoadError::Oom(_))));
        // on a card the engine fills the card's memory first
        assert!(check_memory(Some(info), 8193, false).is_ok());
        for bad in [None, Some(""), Some("MemTotal: 8 kB\n"), Some("MemTotal: x kB\nMemAvailable: 4 kB\n")] {
            assert!(matches!(check_memory(bad, 1, false), Err(LoadError::Unsupported(_))), "{bad:?}");
        }
    }

    #[test]
    fn the_hosts_gpu_number_picks_from_its_visible_list() {
        assert_eq!(vulkan_index(None, 1), Some(1));
        assert_eq!(vulkan_index(Some("1"), 0), Some(1));
        assert_eq!(vulkan_index(Some("2, 0"), 1), Some(0));
        assert_eq!(vulkan_index(Some("1"), 1), None);
        assert_eq!(vulkan_index(Some(""), 0), None);
        assert_eq!(vulkan_index(Some("x"), u8::MAX), None);
    }

    #[test]
    fn a_processor_without_avx2_has_no_path() {
        assert_eq!(cpu_path_from(false, false), None);
        assert_eq!(cpu_path_from(false, true), None);
        assert_eq!(cpu_path_from(true, false), Some("AVX2"));
        assert_eq!(cpu_path_from(true, true), Some("AVX-512"));
    }
}
