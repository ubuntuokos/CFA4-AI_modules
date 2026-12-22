//! Supervised `cfa4-audio-runtime-worker` (AUDIO-LAYER F3, ADR 0022/0023).
//!
//! Persistent child, own process group, JSON-lines protocol, U5 floor, cancel with
//! SHM cleanup, crash isolation and explicit restart. Never downloads.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::SupervisorError;

/// 12 GiB VRAM floor (U5).
pub const AI_VRAM_FLOOR_BYTES: u64 = 12 * 1024 * 1024 * 1024;
/// 16 GiB RAM floor (U5).
pub const AI_RAM_FLOOR_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const PROTOCOL: u32 = 1;
const MAX_LINE: usize = 1024 * 1024;

/// Injected or measured hardware sizes. `None` VRAM fails closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HardwareFloor {
    pub ram_bytes: u64,
    pub vram_bytes: Option<u64>,
}

impl HardwareFloor {
    /// Refuses AI below the floor. Tests inject a snapshot.
    pub fn admit(self) -> Result<(), SupervisorError> {
        if self.ram_bytes < AI_RAM_FLOOR_BYTES {
            return Err(SupervisorError::Config(format!("AI hardware floor: RAM {} < {}", self.ram_bytes, AI_RAM_FLOOR_BYTES)));
        }
        match self.vram_bytes {
            Some(v) if v >= AI_VRAM_FLOOR_BYTES => Ok(()),
            Some(v) => Err(SupervisorError::Config(format!("AI hardware floor: VRAM {v} < {AI_VRAM_FLOOR_BYTES}"))),
            None => Err(SupervisorError::Config("AI hardware floor: VRAM is not measurable".into())),
        }
    }
}

/// How to start the audio worker.
#[derive(Debug, Clone)]
pub struct AudioWorkerConfig {
    pub worker_bin: PathBuf,
    pub shm_dir: PathBuf,
    pub backend: String,
    pub hardware: HardwareFloor,
    pub startup_timeout: Duration,
    pub allow_crash_test: bool,
}

impl AudioWorkerConfig {
    pub fn validate(&self) -> Result<(), SupervisorError> {
        if !self.worker_bin.is_absolute() {
            return Err(SupervisorError::Config("worker_bin must be absolute".into()));
        }
        if !self.shm_dir.is_absolute() {
            return Err(SupervisorError::Config("shm_dir must be absolute".into()));
        }
        if self.backend != "mock" && self.backend != "native" {
            return Err(SupervisorError::Config("backend must be mock or native".into()));
        }
        if self.startup_timeout.is_zero() {
            return Err(SupervisorError::Config("startup_timeout must be non-zero".into()));
        }
        self.hardware.admit()
    }
}

/// A live supervised worker. Dropping it kills the child.
#[derive(Debug)]
pub struct RunningAudioWorker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    shm_dir: PathBuf,
}

impl RunningAudioWorker {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn is_alive(&mut self) -> Result<bool, SupervisorError> {
        self.child.try_wait().map(|s| s.is_none()).map_err(|e| SupervisorError::System(e.to_string()))
    }

    fn send(&mut self, msg: &Value) -> Result<(), SupervisorError> {
        let mut line = serde_json::to_vec(msg).map_err(|e| SupervisorError::System(e.to_string()))?;
        if line.len() > MAX_LINE {
            return Err(SupervisorError::Config("worker message too large".into()));
        }
        line.push(b'\n');
        self.stdin.write_all(&line).and_then(|_| self.stdin.flush()).map_err(|e| SupervisorError::System(e.to_string()))
    }

    fn recv(&mut self) -> Result<Value, SupervisorError> {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).map_err(|e| SupervisorError::System(e.to_string()))?;
        if n == 0 {
            return Err(SupervisorError::ExitedEarly("worker closed stdout".into()));
        }
        if line.len() > MAX_LINE {
            return Err(SupervisorError::BadReadyRecord("worker line too large".into()));
        }
        serde_json::from_str(line.trim()).map_err(|e| SupervisorError::BadReadyRecord(e.to_string()))
    }

    fn next(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    /// Loads a user-supplied local model path. Never downloads.
    pub fn load(&mut self, model_id: &str, path: &Path) -> Result<(), SupervisorError> {
        if !path.is_absolute() {
            return Err(SupervisorError::Config("model path must be absolute".into()));
        }
        let id = self.next();
        self.send(&json!({"type":"load","id":id,"model_id":model_id,"path":path.display().to_string(),"task":"tts"}))?;
        let ev = self.recv()?;
        match ev.get("type").and_then(Value::as_str) {
            Some("loaded") => Ok(()),
            Some("error") => Err(SupervisorError::System(ev.get("message").and_then(Value::as_str).unwrap_or("load failed").into())),
            _ => Err(SupervisorError::BadReadyRecord(format!("unexpected load reply: {ev}"))),
        }
    }

    /// Runs one mock/native job.
    pub fn run(&mut self, job_id: &str, model_id: &str, task: &str, text: &str) -> Result<Value, SupervisorError> {
        let id = self.next();
        self.send(&json!({
            "type":"run","id":id,"job_id":job_id,"model_id":model_id,"task":task,
            "text":text,"language":null,"shm_in":null,"shm_out": format!("cfa4-ai-out-{job_id}"),
            "sample_rate": 48000, "channels": 1
        }))?;
        let ev = self.recv()?;
        match ev.get("type").and_then(Value::as_str) {
            Some("result") => Ok(ev),
            Some("cancelled") => Err(SupervisorError::System("cancelled".into())),
            Some("error") => Err(SupervisorError::System(ev.get("message").and_then(Value::as_str).unwrap_or("run failed").into())),
            None if !self.is_alive()? => Err(SupervisorError::ExitedEarly("worker crashed during run".into())),
            _ => Err(SupervisorError::BadReadyRecord(format!("unexpected run reply: {ev}"))),
        }
    }

    /// Cooperative cancel, then SHM cleanup for this job.
    pub fn cancel(&mut self, job_id: &str) -> Result<(), SupervisorError> {
        let id = self.next();
        self.send(&json!({"type":"cancel","id":id,"job_id":job_id}))?;
        let ev = self.recv()?;
        self.release_job_memory(job_id);
        match ev.get("type").and_then(Value::as_str) {
            Some("cancelled") | Some("error") => Ok(()),
            _ => Err(SupervisorError::BadReadyRecord(format!("unexpected cancel reply: {ev}"))),
        }
    }

    /// Test-only crash of the child. The supervisor object stays usable for restart.
    pub fn crash_test(&mut self) -> Result<(), SupervisorError> {
        let id = self.next();
        let _ = self.send(&json!({"type":"crash_test","id":id}));
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if !self.is_alive()? {
                return Ok(());
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Drops leftover SHM PCM for `job_id` (cancel / crash cleanup).
    pub fn release_job_memory(&self, job_id: &str) {
        let safe: String = job_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(64).collect();
        for name in [format!("cfa4-ai-out-{safe}"), format!("cfa4-ai-out-{safe}.meta.json")] {
            let p = self.shm_dir.join(name);
            let _ = std::fs::remove_file(p);
        }
    }

    /// Orderly shutdown.
    pub fn shutdown(&mut self) -> bool {
        let id = self.next();
        let _ = self.send(&json!({"type":"shutdown","id":id}));
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return true,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                _ => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        false
    }
}

impl Drop for RunningAudioWorker {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            self.shutdown();
        }
    }
}

/// Starts the worker after the U5 floor check. Does not download a runtime.
pub fn start_audio_worker(config: &AudioWorkerConfig) -> Result<RunningAudioWorker, SupervisorError> {
    config.validate()?;
    std::fs::create_dir_all(&config.shm_dir).map_err(|e| SupervisorError::System(e.to_string()))?;
    let mut cmd = Command::new(&config.worker_bin);
    cmd.arg("--backend").arg(&config.backend).arg("--shm-dir").arg(&config.shm_dir);
    if config.allow_crash_test {
        cmd.arg("--allow-crash-test");
    }
    cmd.env_clear().env("HOME", &config.shm_dir).env("RUST_BACKTRACE", "0").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0);
    let mut child = cmd.spawn().map_err(|e| SupervisorError::Spawn(format!("{}: {e}", config.worker_bin.display())))?;
    let stdin = child.stdin.take().ok_or_else(|| SupervisorError::Spawn("no stdin".into()))?;
    let stdout = child.stdout.take().ok_or_else(|| SupervisorError::Spawn("no stdout".into()))?;
    let mut worker = RunningAudioWorker { child, stdin, stdout: BufReader::new(stdout), next_id: 1, shm_dir: config.shm_dir.clone() };
    let id = worker.next();
    worker.send(&json!({"type":"hello","id":id,"protocol":PROTOCOL}))?;
    let deadline = Instant::now() + config.startup_timeout;
    let ev = loop {
        if Instant::now() >= deadline {
            let _ = worker.child.kill();
            return Err(SupervisorError::StartupTimeout);
        }
        match worker.recv() {
            Ok(v) => break v,
            Err(e) => {
                if !worker.is_alive()? {
                    return Err(e);
                }
            }
        }
    };
    if ev.get("type").and_then(Value::as_str) != Some("ready") || ev.get("protocol").and_then(Value::as_u64) != Some(u64::from(PROTOCOL)) {
        let _ = worker.child.kill();
        return Err(SupervisorError::BadReadyRecord(format!("{ev}")));
    }
    Ok(worker)
}

/// After a crash: the previous child is gone; start a new one. The supervisor lives.
pub fn restart_audio_worker(previous: &mut Option<RunningAudioWorker>, config: &AudioWorkerConfig) -> Result<(), SupervisorError> {
    if let Some(mut old) = previous.take() {
        let _ = old.child.kill();
        let _ = old.child.wait();
    }
    *previous = Some(start_audio_worker(config)?);
    Ok(())
}
