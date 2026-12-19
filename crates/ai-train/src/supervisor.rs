//! The worker process: spawn, line protocol, kill. The worker is untrusted and may be killed at any
//! moment; nothing here trusts what it sends or waits for it without a timeout.
//!
//! The environment is scrubbed (no proxy, offline switches for the Python ML libraries, no user
//! site packages), so a dependency inside the worker cannot reach the network by accident.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::error::TrainError;
use crate::protocol::{self, FromWorker, MAX_LINE, ToWorker};

/// How much of the worker's stderr is kept for the error message.
const STDERR_KEEP: usize = 8 * 1024;

/// How to start a worker.
#[derive(Clone, Debug)]
pub struct WorkerCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Extra environment variables (the rest of the environment is cleared).
    pub env: Vec<(String, String)>,
}

impl WorkerCommand {
    pub fn new(program: impl Into<PathBuf>, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self { program: program.into(), args: args.into_iter().map(Into::into).collect(), env: Vec::new() }
    }
}

/// What the reader thread reports.
enum Item {
    Message(FromWorker),
    Failed(TrainError),
    Closed,
}

/// A running worker process.
pub struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Item>,
    stderr: Arc<Mutex<VecDeque<u8>>>,
    threads: Vec<JoinHandle<()>>,
}

impl Worker {
    pub fn spawn(command: &WorkerCommand) -> Result<Self, TrainError> {
        let mut cmd = Command::new(&command.program);
        cmd.args(&command.args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C.UTF-8")
            .env("HF_HUB_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("HF_DATASETS_OFFLINE", "1")
            .env("WANDB_MODE", "disabled")
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .envs(command.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| TrainError::Worker(format!("cannot start {}: {e}", command.program.display())))?;
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(TrainError::Worker("worker pipes missing".into()));
        };
        let (tx, rx) = mpsc::channel();
        let reader = thread::spawn(move || {
            // The worker's failure stays in the worker: a panic here becomes a protocol error.
            let outcome = catch_unwind(AssertUnwindSafe(|| read_lines(stdout, &tx)));
            if outcome.is_err() {
                let _ = tx.send(Item::Failed(TrainError::Worker("reader thread failed".into())));
            }
            let _ = tx.send(Item::Closed);
        });
        let kept = Arc::new(Mutex::new(VecDeque::new()));
        let sink = Arc::clone(&kept);
        let drain = thread::spawn(move || {
            let _ = catch_unwind(AssertUnwindSafe(|| drain_stderr(stderr, &sink)));
        });
        Ok(Self { child, stdin: Some(stdin), rx, stderr: kept, threads: vec![reader, drain] })
    }

    pub fn send(&mut self, message: &ToWorker) -> Result<(), TrainError> {
        let line = protocol::encode(message)?;
        let stdin = self.stdin.as_mut().ok_or_else(|| TrainError::Worker("worker input is closed".into()))?;
        stdin.write_all(&line).and_then(|()| stdin.flush()).map_err(|e| TrainError::Worker(format!("cannot write to the worker: {e}")))
    }

    /// The next message, `Ok(None)` after `timeout` with nothing, or an error when the worker sent
    /// garbage or ended. The error carries the tail of the worker's stderr.
    pub fn recv(&mut self, timeout: Duration) -> Result<Option<FromWorker>, TrainError> {
        match self.rx.recv_timeout(timeout) {
            Ok(Item::Message(m)) => Ok(Some(m)),
            Ok(Item::Failed(e)) => {
                self.kill();
                Err(e)
            }
            Ok(Item::Closed) | Err(RecvTimeoutError::Disconnected) => Err(TrainError::Worker(format!("worker ended: {}", self.stderr_tail()))),
            Err(RecvTimeoutError::Timeout) => Ok(None),
        }
    }

    /// The last bytes the worker wrote to stderr.
    pub fn stderr_tail(&self) -> String {
        let guard = self.stderr.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes: Vec<u8> = guard.iter().copied().collect();
        String::from_utf8_lossy(&bytes).trim().to_owned()
    }

    /// Close the input and wait up to `grace` for the worker to leave; kill it after that.
    pub fn finish(&mut self, grace: Duration) {
        self.stdin = None;
        let deadline = std::time::Instant::now() + grace;
        while std::time::Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        self.kill();
    }

    /// Kill the process at once (a crash, as far as the run is concerned).
    pub fn kill(&mut self) {
        self.stdin = None;
        // The worker leads its own process group: its helpers die with it and cannot keep the
        // pipes open.
        if let Some(pid) = i32::try_from(self.child.id()).ok().and_then(rustix::process::Pid::from_raw) {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.kill();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn read_lines(stdout: impl Read, tx: &mpsc::Sender<Item>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut line = Vec::new();
        // One more byte than allowed, so an over-long line is seen as such and not split.
        let n = match reader.by_ref().take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line) {
            Ok(n) => n,
            Err(e) => {
                let _ = tx.send(Item::Failed(TrainError::Io(e)));
                return;
            }
        };
        if n == 0 {
            return;
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if line.len() > MAX_LINE {
            let _ = tx.send(Item::Failed(TrainError::protocol_line_too_long()));
            return;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let item = match protocol::decode(&line) {
            Ok(m) => Item::Message(m),
            Err(e) => {
                let _ = tx.send(Item::Failed(e));
                return;
            }
        };
        if tx.send(item).is_err() {
            return;
        }
    }
}

fn drain_stderr(mut stderr: impl Read, sink: &Mutex<VecDeque<u8>>) {
    let mut buf = [0u8; 4096];
    while let Ok(n) = stderr.read(&mut buf) {
        if n == 0 {
            return;
        }
        let mut guard = sink.lock().unwrap_or_else(PoisonError::into_inner);
        guard.extend(buf.get(..n).unwrap_or_default());
        while guard.len() > STDERR_KEEP {
            guard.pop_front();
        }
    }
}

impl TrainError {
    fn protocol_line_too_long() -> Self {
        Self::Protocol("line too long".into())
    }
}
