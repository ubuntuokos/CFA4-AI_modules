//! CFA4's side: [`RawClip`] runs an adapter program and decodes frames through it.
//!
//! The adapter runs in its own process group with a cleared environment (only `PATH`,
//! `LD_LIBRARY_PATH` and what the [`AdapterSpec`] adds) and no stderr. A reader thread hands
//! every reply over a channel, so a hung adapter costs one timeout, not the application. Crash,
//! hang, garbage, oversized frame and wrong version are all [`AdapterError`]s.

use std::io::BufWriter;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use cfa4_color::ColorInfo;
use cfa4_frame::{PixelData, VideoFrame};
use cfa4_time::FrameRate;
use rustix::process::{Pid, Signal, kill_process_group};

use crate::protocol::{AdapterMsg, ClipInfo, DEFAULT_MAX_MESSAGE, FrameMsg, HostMsg, ProtocolError, VERSION};

/// How to start an adapter.
#[derive(Clone, Debug)]
pub struct AdapterSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Extra environment variables (the environment is otherwise cleared).
    pub env: Vec<(String, String)>,
    /// How long any one reply may take.
    pub timeout: Duration,
    /// Largest message accepted from the adapter.
    pub max_message: usize,
}

impl AdapterSpec {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self { program: program.into(), args: Vec::new(), env: Vec::new(), timeout: Duration::from_secs(30), max_message: DEFAULT_MAX_MESSAGE }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("the adapter cannot be started: {0}")]
    Spawn(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("the adapter did not answer within {0:?}")]
    Timeout(Duration),
    #[error("the adapter stopped ({0})")]
    Crashed(String),
    #[error("the adapter reports error {code}: {message}")]
    Adapter { code: u16, message: String },
}

impl From<ProtocolError> for AdapterError {
    fn from(e: ProtocolError) -> Self {
        AdapterError::Protocol(e.to_string())
    }
}

/// An open clip behind a running adapter.
pub struct RawClip {
    child: Child,
    stdin: Option<BufWriter<ChildStdin>>,
    replies: Receiver<Result<AdapterMsg, ProtocolError>>,
    timeout: Duration,
    info: ClipInfo,
    name: String,
    adapter_version: String,
    dead: bool,
}

fn signal_group(child: &Child, sig: Signal) {
    if let Some(pid) = Pid::from_raw(child.id().cast_signed()) {
        let _ = kill_process_group(pid, sig);
    }
}

impl RawClip {
    /// Starts the adapter, checks its version and opens `path` with `settings`.
    pub fn open(spec: &AdapterSpec, path: &str, settings: &[(String, String)]) -> Result<RawClip, AdapterError> {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0);
        for key in ["PATH", "LD_LIBRARY_PATH"] {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
        }
        cmd.envs(spec.env.iter().map(|(k, v)| (k, v)));
        let mut child = None;
        for attempt in 0..50 {
            match cmd.spawn() {
                Ok(c) => {
                    child = Some(c);
                    break;
                }
                // a just-written program can be briefly busy
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempt < 49 => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(AdapterError::Spawn(format!("{}: {e}", spec.program.display()))),
            }
        }
        let mut child = child.ok_or_else(|| AdapterError::Spawn("could not start".into()))?;
        let stdin = child.stdin.take().map(BufWriter::new);
        let mut stdout = child.stdout.take().ok_or_else(|| AdapterError::Spawn("no stdout".into()))?;
        let (tx, replies) = channel();
        let max = spec.max_message;
        std::thread::spawn(move || {
            loop {
                let r = AdapterMsg::read(&mut stdout, max);
                let stop = r.is_err();
                if tx.send(r).is_err() || stop {
                    break;
                }
            }
        });
        let mut clip = RawClip {
            child,
            stdin,
            replies,
            timeout: spec.timeout,
            info: ClipInfo {
                width: 0,
                height: 0,
                bits: 8,
                fps_num: 1,
                fps_den: 1,
                frames: 0,
                timecode: None,
                reel: String::new(),
                clip: String::new(),
                colour: String::new(),
            },
            name: String::new(),
            adapter_version: String::new(),
            dead: false,
        };
        clip.send(&HostMsg::Hello { version: VERSION, host: "cfa4".into() })?;
        match clip.receive()? {
            AdapterMsg::HelloAck { version, name, adapter_version } if version == VERSION => {
                clip.name = name;
                clip.adapter_version = adapter_version;
            }
            AdapterMsg::HelloAck { version, .. } => return Err(AdapterError::Protocol(format!("the adapter speaks version {version}, CFA4 speaks {VERSION}"))),
            other => return Err(unexpected(&other)),
        }
        clip.send(&HostMsg::Open { path: path.into(), settings: settings.to_vec() })?;
        match clip.receive()? {
            AdapterMsg::Opened(info) => clip.info = info,
            other => return Err(unexpected(&other)),
        }
        Ok(clip)
    }

    pub fn info(&self) -> &ClipInfo {
        &self.info
    }
    pub fn adapter_name(&self) -> &str {
        &self.name
    }
    pub fn adapter_version(&self) -> &str {
        &self.adapter_version
    }

    /// Decodes frame `index` (full resolution unless `proxy`).
    pub fn frame(&mut self, index: u64, proxy: bool) -> Result<VideoFrame, AdapterError> {
        if index >= self.info.frames {
            return Err(AdapterError::Adapter { code: 0, message: format!("frame {index} is past the end ({} frames)", self.info.frames) });
        }
        self.send(&HostMsg::GetFrame { index, proxy })?;
        match self.receive()? {
            AdapterMsg::Frame(f) => self.to_video_frame(f, index, proxy),
            other => Err(unexpected(&other)),
        }
    }

    fn to_video_frame(&self, f: FrameMsg, index: u64, proxy: bool) -> Result<VideoFrame, AdapterError> {
        let bad = |m: String| Err(AdapterError::Protocol(m));
        if f.index != index {
            return bad(format!("asked for frame {index}, got {}", f.index));
        }
        if !proxy && (f.width != self.info.width || f.height != self.info.height) {
            return bad(format!("frame is {}x{}, the clip is {}x{}", f.width, f.height, self.info.width, self.info.height));
        }
        if proxy && (f.width > self.info.width || f.height > self.info.height) {
            return bad("a proxy frame is larger than the clip".into());
        }
        if f.bits != self.info.bits {
            return bad(format!("frame has {} bits, the clip {}", f.bits, self.info.bits));
        }
        let n = f.width as usize * f.height as usize;
        let (mut r, mut g, mut b) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
        for px in f.samples.chunks_exact(3) {
            r.push(px[0]);
            g.push(px[1]);
            b.push(px[2]);
        }
        let fps = FrameRate::new(i64::from(self.info.fps_num), i64::from(self.info.fps_den));
        let mut v = VideoFrame {
            width: f.width,
            height: f.height,
            data: PixelData::Rgb16 { planes: [Arc::new(r), Arc::new(g), Arc::new(b)], bits: u32::from(f.bits), alpha: None },
            color: ColorInfo::SRGB_FULL,
            par: (1, 1),
            pts: fps.tick_of(i64::try_from(index).unwrap_or(i64::MAX)),
            layout: Default::default(),
        };
        v.par = (1, 1);
        Ok(v)
    }

    fn send(&mut self, m: &HostMsg) -> Result<(), AdapterError> {
        let w = self.stdin.as_mut().ok_or_else(|| AdapterError::Crashed("closed".into()))?;
        if let Err(e) = m.write(w) {
            return Err(self.fail(AdapterError::Crashed(format!("cannot write to it: {e}"))));
        }
        Ok(())
    }

    fn receive(&mut self) -> Result<AdapterMsg, AdapterError> {
        if self.dead {
            return Err(AdapterError::Crashed("already stopped".into()));
        }
        match self.replies.recv_timeout(self.timeout) {
            Ok(Ok(AdapterMsg::Error { code, message, fatal })) => {
                if fatal {
                    self.kill();
                }
                Err(AdapterError::Adapter { code, message })
            }
            Ok(Ok(m)) => Ok(m),
            Ok(Err(ProtocolError::Truncated | ProtocolError::Io(_))) => {
                let status = self.reap();
                Err(self.fail(AdapterError::Crashed(status)))
            }
            Ok(Err(e)) => Err(self.fail(e.into())),
            Err(RecvTimeoutError::Timeout) => Err(self.fail(AdapterError::Timeout(self.timeout))),
            Err(RecvTimeoutError::Disconnected) => {
                let status = self.reap();
                Err(self.fail(AdapterError::Crashed(status)))
            }
        }
    }

    fn fail(&mut self, e: AdapterError) -> AdapterError {
        self.kill();
        e
    }

    fn reap(&mut self) -> String {
        for _ in 0..100 {
            if let Ok(Some(s)) = self.child.try_wait() {
                return describe(s);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        "its output ended".into()
    }

    fn kill(&mut self) {
        self.dead = true;
        self.stdin = None;
        signal_group(&self.child, Signal::KILL);
        let _ = self.child.wait();
    }
}

fn describe(s: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match (s.code(), s.signal()) {
        (Some(c), _) => format!("exit code {c}"),
        (_, Some(sig)) => format!("signal {sig}"),
        _ => "unknown status".into(),
    }
}

fn unexpected(m: &AdapterMsg) -> AdapterError {
    AdapterError::Protocol(format!(
        "unexpected reply: {}",
        match m {
            AdapterMsg::HelloAck { .. } => "HelloAck",
            AdapterMsg::Opened(_) => "Opened",
            AdapterMsg::Frame(_) => "Frame",
            AdapterMsg::Error { .. } => "Error",
        }
    ))
}

impl Drop for RawClip {
    fn drop(&mut self) {
        if !self.dead {
            if let Some(w) = self.stdin.as_mut() {
                let _ = HostMsg::Close.write(w);
            }
            self.stdin = None;
            for _ in 0..50 {
                if matches!(self.child.try_wait(), Ok(Some(_))) {
                    signal_group(&self.child, Signal::KILL);
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            signal_group(&self.child, Signal::KILL);
            let _ = self.child.wait();
        }
    }
}
