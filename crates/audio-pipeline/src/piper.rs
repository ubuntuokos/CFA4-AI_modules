//! Hungarian / Piper TTS through the existing `cfa4-piper-worker` (ort, separate process).
//! This module is a host client. It is not a second Piper runner and never downloads a model.

use std::io::{BufReader, BufWriter};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use cfa4_ai_protocol::{
    Buffer, BufferKind, Device, Hello, Load, Message, MessageReader, PROTOCOL_VERSION, PixelFormat, Run, Shutdown, Tier, VersionRange, write_message,
};
use tokio_util::sync::CancellationToken;

use crate::error::{PipelineError, Result};
use crate::pipeline::ModelRef;

/// PCM from one Piper run.
#[derive(Debug, Clone)]
pub struct PiperAudio {
    pub pcm: Vec<f32>,
    pub sample_rate: u32,
}

/// Piper synthesis port. Production starts the existing ort worker.
#[async_trait]
pub trait PiperSynth: Send + Sync {
    async fn speak(&self, job_id: &str, model: &ModelRef, text: &str, cancel: CancellationToken) -> Result<PiperAudio>;
}

/// Host client for the existing `cfa4-piper-worker` binary.
pub struct WorkerPiper {
    pub worker_bin: PathBuf,
    pub shm_dir: PathBuf,
}

impl WorkerPiper {
    /// Looks up `CFA4_PIPER_WORKER`, then a sibling of the current executable, then `PATH`.
    /// Shared memory is `/dev/shm`, matching `cfa4-piper-worker`.
    pub fn discover() -> Result<Self> {
        Ok(Self { worker_bin: find_worker_bin()?, shm_dir: PathBuf::from(cfa4_piper_shm()) })
    }
}

fn cfa4_piper_shm() -> &'static str {
    "/dev/shm"
}

fn find_worker_bin() -> Result<PathBuf> {
    if let Ok(p) = std::env::var("CFA4_PIPER_WORKER") {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Ok(path);
        }
        return Err(PipelineError::Runtime(format!("CFA4_PIPER_WORKER is not a file: {}", path.display())));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("cfa4-piper-worker");
        if sibling.is_file() {
            return Ok(sibling);
        }
        if let Some(debug) = dir.parent() {
            let cand = debug.join("cfa4-piper-worker");
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    if let Ok(path) = which_bin("cfa4-piper-worker") {
        return Ok(path);
    }
    Err(PipelineError::Runtime("cfa4-piper-worker is not installed; Piper TTS does not fall back to the audio.cpp worker".into()))
}

fn which_bin(name: &str) -> std::result::Result<PathBuf, ()> {
    let Ok(paths) = std::env::var("PATH") else { return Err(()) };
    for dir in paths.split(':') {
        let cand = Path::new(dir).join(name);
        if cand.is_file() {
            return Ok(cand);
        }
    }
    Err(())
}

fn voice_impl(model: &ModelRef) -> Result<(String, PathBuf)> {
    let path = &model.path;
    let stem = path.file_stem().and_then(|s| s.to_str()).ok_or(PipelineError::Invalid("piper model path has no file stem"))?;
    let voice = stem.to_ascii_lowercase().replace('_', "-");
    if voice.is_empty() || voice.len() > 63 || !voice.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-') {
        return Err(PipelineError::Invalid("piper voice id is not a protocol impl tail"));
    }
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).ok_or(PipelineError::Invalid("piper model path has no directory"))?;
    Ok((format!("piper-{voice}"), dir.to_path_buf()))
}

fn shm_token(job_id: &str, suffix: &str) -> String {
    let clean: String = job_id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(24).collect();
    format!("/cfa4-ai-p{suffix}{clean}")
}

fn shm_path(dir: &Path, name: &str) -> Result<PathBuf> {
    let rest = name.strip_prefix('/').ok_or(PipelineError::Invalid("bad shm name"))?;
    if rest.contains('/') {
        return Err(PipelineError::Invalid("bad shm name"));
    }
    Ok(dir.join(rest))
}

fn write_shm(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    std::fs::write(shm_path(dir, name)?, bytes).map_err(|e| PipelineError::Runtime(e.to_string()))
}

fn read_shm(dir: &Path, name: &str, len: u64) -> Result<Vec<u8>> {
    let data = std::fs::read(shm_path(dir, name)?).map_err(|e| PipelineError::Runtime(e.to_string()))?;
    let n = usize::try_from(len).map_err(|_| PipelineError::Invalid("shm length is too large"))?;
    if n > data.len() {
        return Err(PipelineError::Runtime("piper worker wrote past the output buffer".into()));
    }
    Ok(data.get(..n).unwrap_or(&[]).to_vec())
}

fn buf(name: &str, len: u64, kind: BufferKind, format: Option<PixelFormat>) -> Buffer {
    Buffer { shm: name.to_owned(), offset: 0, len, kind, width: None, height: None, stride: None, frames: None, format, color: None, premultiplied: None }
}

struct WorkerGuard {
    child: Child,
    sock: PathBuf,
    shm: Vec<PathBuf>,
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.sock);
        for p in &self.shm {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn send(stream: &mut UnixStream, msg: &Message) -> Result<()> {
    let mut w = BufWriter::new(stream.try_clone().map_err(|e| PipelineError::Runtime(e.to_string()))?);
    write_message(&mut w, msg).map_err(|e| PipelineError::Runtime(e.to_string()))?;
    use std::io::Write;
    w.flush().map_err(|e| PipelineError::Runtime(e.to_string()))
}

fn recv(reader: &mut MessageReader<BufReader<UnixStream>>) -> Result<Message> {
    reader.next_message().map_err(|e| PipelineError::Runtime(e.to_string()))?.ok_or_else(|| PipelineError::Runtime("piper worker closed the socket".into()))
}

fn expect_reply(msg: Message, reply_to: u64) -> Result<Message> {
    match msg {
        Message::Error(e) => Err(PipelineError::Runtime(format!("piper worker: {}", e.message))),
        other if other.id() != 0 => {
            let _ = reply_to;
            Ok(other)
        }
        other => Ok(other),
    }
}

fn run_worker(bin: &Path, shm_dir: &Path, job_id: &str, model: &ModelRef, text: &str) -> Result<PiperAudio> {
    let (implementation, weights_dir) = voice_impl(model)?;
    let sock = std::env::temp_dir().join(format!("cfa4-piper-{}-{}.sock", std::process::id(), job_id.chars().take(16).collect::<String>()));
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock).map_err(|e| PipelineError::Runtime(e.to_string()))?;
    listener.set_nonblocking(true).map_err(|e| PipelineError::Runtime(e.to_string()))?;

    let mut child = Command::new(bin)
        .env("CFA4_AI_SOCKET", &sock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| PipelineError::Runtime(format!("cannot start cfa4-piper-worker: {e}")))?;

    let started = Instant::now();
    let stream = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() > Duration::from_secs(5) {
                    let _ = child.kill();
                    return Err(PipelineError::Runtime("cfa4-piper-worker did not connect".into()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(PipelineError::Runtime(e.to_string()));
            }
        }
    };
    stream.set_nonblocking(false).map_err(|e| PipelineError::Runtime(e.to_string()))?;

    let text_name = shm_token(job_id, "t");
    let audio_name = shm_token(job_id, "a");
    let info_name = shm_token(job_id, "i");
    let text_json = serde_json::json!({"text": text}).to_string();
    write_shm(shm_dir, &text_name, text_json.as_bytes())?;
    let audio_cap = 64u64 << 20;
    write_shm(shm_dir, &audio_name, &vec![0u8; usize::try_from(audio_cap).unwrap_or(0)])?;
    write_shm(shm_dir, &info_name, &[0u8; 256])?;

    let mut guard =
        WorkerGuard { child, sock: sock.clone(), shm: vec![shm_path(shm_dir, &text_name)?, shm_path(shm_dir, &audio_name)?, shm_path(shm_dir, &info_name)?] };

    let mut writer = stream.try_clone().map_err(|e| PipelineError::Runtime(e.to_string()))?;
    let mut reader = MessageReader::new(BufReader::new(stream));

    send(&mut writer, &Message::Hello(Hello { id: 1, protocol: VersionRange { min: 1, max: PROTOCOL_VERSION }, host: "cfa4-audio-pipeline".into() }))?;
    match expect_reply(recv(&mut reader)?, 1)? {
        Message::Caps(_) => {}
        other => return Err(PipelineError::Runtime(format!("piper worker hello answered {}", other.kind()))),
    }

    send(
        &mut writer,
        &Message::Load(Load {
            id: 2,
            implementation: implementation.clone(),
            device: Device::Cpu,
            precision: None,
            weights_dir: Some(weights_dir.display().to_string()),
        }),
    )?;
    match expect_reply(recv(&mut reader)?, 2)? {
        Message::Loaded(_) => {}
        other => return Err(PipelineError::Runtime(format!("piper worker load answered {}", other.kind()))),
    }

    let mut inputs = std::collections::BTreeMap::new();
    inputs.insert("text".into(), buf(&text_name, u64::try_from(text_json.len()).unwrap_or(0), BufferKind::Json, None));
    let mut outputs = std::collections::BTreeMap::new();
    outputs.insert("audio".into(), buf(&audio_name, audio_cap, BufferKind::Audio, Some(PixelFormat::PcmF32)));
    outputs.insert("info".into(), buf(&info_name, 256, BufferKind::Json, None));

    send(
        &mut writer,
        &Message::Run(Run {
            id: 3,
            job: job_id.to_owned(),
            implementation,
            device: Device::Cpu,
            inputs,
            outputs,
            params: serde_json::Map::new(),
            tier: Tier::Standard,
            seed: None,
            range: None,
            chunk: None,
            sequence: None,
        }),
    )?;
    let result = match expect_reply(recv(&mut reader)?, 3)? {
        Message::Result(r) => r,
        other => return Err(PipelineError::Runtime(format!("piper worker run answered {}", other.kind()))),
    };

    let _ = send(&mut writer, &Message::Shutdown(Shutdown { id: 4 }));
    let _ = guard.child.wait();

    let audio_len = result.outputs.get("audio").map(|b| b.len).unwrap_or(0);
    let info_len = result.outputs.get("info").map(|b| b.len).unwrap_or(0);
    let info_bytes = read_shm(shm_dir, &info_name, info_len)?;
    let info: serde_json::Value = serde_json::from_slice(&info_bytes).unwrap_or(serde_json::Value::Null);
    let sample_rate = info.get("sample_rate").and_then(|v| v.as_u64()).and_then(|n| u32::try_from(n).ok()).unwrap_or(22_050);
    let audio_bytes = read_shm(shm_dir, &audio_name, audio_len)?;
    if audio_bytes.len() % 4 != 0 {
        return Err(PipelineError::Runtime("piper worker audio is not pcm-f32".into()));
    }
    let mut pcm = Vec::with_capacity(audio_bytes.len() / 4);
    for chunk in audio_bytes.chunks_exact(4) {
        let arr = [*chunk.first().unwrap_or(&0), *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0), *chunk.get(3).unwrap_or(&0)];
        pcm.push(f32::from_le_bytes(arr));
    }
    Ok(PiperAudio { pcm, sample_rate })
}

#[async_trait]
impl PiperSynth for WorkerPiper {
    async fn speak(&self, job_id: &str, model: &ModelRef, text: &str, cancel: CancellationToken) -> Result<PiperAudio> {
        if cancel.is_cancelled() {
            return Err(PipelineError::Runtime("piper tts cancelled".into()));
        }
        let bin = self.worker_bin.clone();
        let shm = self.shm_dir.clone();
        let job = job_id.to_owned();
        let model = model.clone();
        let text = text.to_owned();
        tokio::task::spawn_blocking(move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_worker(&bin, &shm, &job, &model, &text)))
                .unwrap_or_else(|_| Err(PipelineError::Runtime("piper worker host panicked".into())))
        })
        .await
        .map_err(|e| PipelineError::Runtime(e.to_string()))?
    }
}
