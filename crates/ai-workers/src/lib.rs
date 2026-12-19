//! CFA4 AI worker supervisor (AI-F2 WP2; layer L3; no UI, no network, no `unsafe`).
//!
//! A worker is a separate child process that runs one model for the Job Manager
//! (`cfa4-ai-jobs`). This crate starts it, talks to it over **JSON lines on stdin/stdout**
//! (protocol version [`PROTOCOL`]), and turns everything that can go wrong into a
//! [`FailureKind`] the Job Manager's retry policy understands:
//!
//! - the worker must announce itself (`ready`, same protocol) within the start timeout;
//! - every line the worker sends is bounded ([`MAX_LINE`]) and strictly parsed; a bad, oversize
//!   or unexpected line kills the worker (`worker_crash`);
//! - a run has a deadline (`timeout`, the worker is killed), can be cancelled (a `cancel` line, a
//!   grace period, then a kill) and reports progress;
//! - an exit by `SIGKILL` that we did not send is reported as `out_of_memory` (the kernel's OOM
//!   killer or a cgroup limit), any other signal or exit as `worker_crash`;
//! - the child gets a cleared environment, no stderr and its own process group; it is killed when
//!   dropped; a reader thread never panics the supervisor (`catch_unwind`).
//!
//! Not here (later steps): sandboxing and network egress enforcement (F7), restart policy and the
//! database record of the attempts (`cfa4-ai-jobs`, WP4), the ONNX worker itself (WP3).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub use cfa4_ai_jobs::FailureKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The worker protocol version.
pub const PROTOCOL: u32 = 1;
/// Longest line accepted from a worker, in bytes.
pub const MAX_LINE: usize = 1024 * 1024;
const POLL: Duration = Duration::from_millis(25);
const SIGKILL: i32 = 9;

/// Supervisor to worker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum ToWorker {
    Run { job_id: String, seed: u64, params: Value, input: Value },
    Cancel,
    Shutdown,
}

/// Worker to supervisor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum FromWorker {
    Ready {
        protocol: u32,
    },
    /// Thousandths done, 0..=1000.
    Progress {
        permille: u32,
    },
    Result {
        output: Value,
    },
    Error {
        kind: FailureKind,
        message: String,
    },
    Cancelled,
}

/// How to start a worker. The environment is cleared; only `env` is passed.
#[derive(Clone, Debug)]
pub struct WorkerCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    /// From spawn to the `ready` line.
    pub ready: Duration,
    /// After a `cancel` or `shutdown` line, before the kill.
    pub grace: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self { ready: Duration::from_secs(30), grace: Duration::from_secs(5) }
    }
}

/// What to run.
#[derive(Clone, Debug)]
pub struct RunRequest {
    pub job_id: String,
    pub seed: u64,
    pub params: Value,
    pub input: Value,
}

/// Why a start or a run failed, in the Job Manager's terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerFailure {
    pub kind: FailureKind,
    pub detail: String,
}

impl std::fmt::Display for WorkerFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.detail)
    }
}

impl std::error::Error for WorkerFailure {}

fn fail(kind: FailureKind, detail: impl Into<String>) -> WorkerFailure {
    WorkerFailure { kind, detail: detail.into() }
}

/// The end of a run that did not fail.
#[derive(Clone, Debug, PartialEq)]
pub enum RunOutcome {
    Done(Value),
    Cancelled,
}

enum Event {
    Line(String),
    /// The line was too long or not UTF-8.
    Bad(String),
    Eof,
}

enum LineRead {
    Line,
    TooLong,
    Eof,
}

fn read_line_bounded<R: BufRead>(r: &mut R, max: usize, buf: &mut Vec<u8>) -> io::Result<LineRead> {
    buf.clear();
    loop {
        let avail = r.fill_buf()?;
        if avail.is_empty() {
            return Ok(if buf.is_empty() { LineRead::Eof } else { LineRead::Line });
        }
        match avail.iter().position(|&b| b == b'\n') {
            Some(i) => {
                if buf.len().saturating_add(i) > max {
                    return Ok(LineRead::TooLong);
                }
                buf.extend_from_slice(avail.get(..i).unwrap_or_default());
                r.consume(i.saturating_add(1));
                return Ok(LineRead::Line);
            }
            None => {
                let n = avail.len();
                if buf.len().saturating_add(n) > max {
                    return Ok(LineRead::TooLong);
                }
                buf.extend_from_slice(avail);
                r.consume(n);
            }
        }
    }
}

fn reader_thread(out: ChildStdout, tx: Sender<Event>) {
    let tx2 = tx.clone();
    let _ = catch_unwind(AssertUnwindSafe(move || {
        let mut r = BufReader::new(out);
        let mut buf = Vec::new();
        loop {
            match read_line_bounded(&mut r, MAX_LINE, &mut buf) {
                Ok(LineRead::Line) => {
                    let ev = match String::from_utf8(std::mem::take(&mut buf)) {
                        Ok(s) => Event::Line(s),
                        Err(_) => Event::Bad("line is not UTF-8".into()),
                    };
                    let bad = matches!(ev, Event::Bad(_));
                    if tx.send(ev).is_err() || bad {
                        return;
                    }
                }
                Ok(LineRead::TooLong) => {
                    let _ = tx.send(Event::Bad(format!("line longer than {MAX_LINE} bytes")));
                    return;
                }
                Ok(LineRead::Eof) | Err(_) => {
                    let _ = tx.send(Event::Eof);
                    return;
                }
            }
        }
    }));
    let _ = tx2.send(Event::Eof);
}

/// A running worker process.
pub struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Event>,
    timeouts: Timeouts,
    killed_by_us: bool,
    dead: bool,
}

impl Worker {
    /// Starts the worker and waits for its `ready` line.
    pub fn start(cmd: &WorkerCommand, timeouts: Timeouts) -> Result<Self, WorkerFailure> {
        let mut command = Command::new(&cmd.program);
        command.args(&cmd.args).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0);
        for (k, v) in &cmd.env {
            command.env(k, v);
        }
        let mut child = command.spawn().map_err(|e| fail(FailureKind::WorkerCrash, format!("cannot start worker: {e}")))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(fail(FailureKind::WorkerCrash, "worker pipes missing"));
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || reader_thread(stdout, tx));
        let mut w = Self { child, stdin: Some(stdin), rx, timeouts, killed_by_us: false, dead: false };
        let deadline = Instant::now() + timeouts.ready;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(w.kill_with(FailureKind::Timeout, "worker did not become ready in time"));
            }
            match w.rx.recv_timeout(left.min(POLL)) {
                Ok(Event::Line(text)) => {
                    return match serde_json::from_str::<FromWorker>(&text) {
                        Ok(FromWorker::Ready { protocol }) if protocol == PROTOCOL => Ok(w),
                        Ok(FromWorker::Ready { protocol }) => {
                            Err(w.kill_with(FailureKind::WorkerCrash, format!("worker speaks protocol {protocol}, expected {PROTOCOL}")))
                        }
                        Ok(_) | Err(_) => Err(w.kill_with(FailureKind::WorkerCrash, "first line is not a ready message")),
                    };
                }
                Ok(Event::Bad(why)) => return Err(w.kill_with(FailureKind::WorkerCrash, why)),
                Ok(Event::Eof) | Err(RecvTimeoutError::Disconnected) => return Err(w.exited("worker ended before it was ready")),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn send(&mut self, msg: &ToWorker) -> Result<(), WorkerFailure> {
        let mut line = serde_json::to_vec(msg).map_err(|e| fail(FailureKind::InvalidRequest, format!("request is not serialisable: {e}")))?;
        if line.len() > MAX_LINE {
            return Err(fail(FailureKind::InvalidRequest, "request is larger than the line limit"));
        }
        line.push(b'\n');
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(fail(FailureKind::WorkerCrash, "worker input is closed"));
        };
        stdin.write_all(&line).and_then(|()| stdin.flush()).map_err(|e| fail(FailureKind::WorkerCrash, format!("cannot write to worker: {e}")))
    }

    fn kill_with(&mut self, kind: FailureKind, detail: impl Into<String>) -> WorkerFailure {
        self.killed_by_us = true;
        self.dead = true;
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
        fail(kind, detail)
    }

    /// The worker ended by itself: classify its exit status.
    fn exited(&mut self, context: &str) -> WorkerFailure {
        self.dead = true;
        self.stdin = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        let status = loop {
            match self.child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                _ => break None,
            }
        };
        let Some(status) = status else {
            return self.kill_with(FailureKind::WorkerCrash, format!("{context}: output closed but the process did not exit"));
        };
        match (status.signal(), status.code()) {
            (Some(SIGKILL), _) if !self.killed_by_us => fail(FailureKind::OutOfMemory, format!("{context}: killed by SIGKILL (out of memory)")),
            (Some(sig), _) => fail(FailureKind::WorkerCrash, format!("{context}: killed by signal {sig}")),
            (None, Some(code)) => fail(FailureKind::WorkerCrash, format!("{context}: exit code {code}")),
            (None, None) => fail(FailureKind::WorkerCrash, format!("{context}: unknown exit")),
        }
    }

    /// Whether the worker can take another run.
    pub fn is_alive(&self) -> bool {
        !self.dead
    }

    /// Runs one job. `progress` gets thousandths done. After `Done` the worker takes the next
    /// run; after any failure or `Cancelled` by kill it is dead (`is_alive() == false`).
    pub fn run(&mut self, req: &RunRequest, deadline: Duration, cancel: &AtomicBool, mut progress: impl FnMut(u32)) -> Result<RunOutcome, WorkerFailure> {
        if self.dead {
            return Err(fail(FailureKind::WorkerCrash, "worker is not running"));
        }
        self.send(&ToWorker::Run { job_id: req.job_id.clone(), seed: req.seed, params: req.params.clone(), input: req.input.clone() }).inspect_err(|e| {
            // a request we could not build leaves the worker untouched; a failed write means it is gone
            if e.kind == FailureKind::WorkerCrash {
                self.dead = true;
            }
        })?;
        let end = Instant::now() + deadline;
        let mut cancel_sent: Option<Instant> = None;
        loop {
            let now = Instant::now();
            if cancel.load(Ordering::SeqCst) && cancel_sent.is_none() {
                let _ = self.send(&ToWorker::Cancel);
                cancel_sent = Some(now);
            }
            if let Some(at) = cancel_sent
                && now.duration_since(at) >= self.timeouts.grace
            {
                self.kill_with(FailureKind::Timeout, "cancelled");
                return Ok(RunOutcome::Cancelled);
            }
            if now >= end {
                return Err(self.kill_with(FailureKind::Timeout, "job exceeded its deadline"));
            }
            match self.rx.recv_timeout(POLL) {
                Ok(Event::Line(text)) => match serde_json::from_str::<FromWorker>(&text) {
                    Ok(FromWorker::Progress { permille }) if permille <= 1000 => progress(permille),
                    Ok(FromWorker::Result { output }) => return Ok(RunOutcome::Done(output)),
                    Ok(FromWorker::Error { kind, message }) => {
                        self.dead = true;
                        self.stdin = None;
                        let _ = self.child.kill();
                        let _ = self.child.wait();
                        return Err(fail(kind, message));
                    }
                    Ok(FromWorker::Cancelled) if cancel_sent.is_some() => return Ok(RunOutcome::Cancelled),
                    Ok(_) | Err(_) => return Err(self.kill_with(FailureKind::WorkerCrash, "unexpected or malformed worker message")),
                },
                Ok(Event::Bad(why)) => return Err(self.kill_with(FailureKind::WorkerCrash, why)),
                Ok(Event::Eof) | Err(RecvTimeoutError::Disconnected) => return Err(self.exited("worker ended during the run")),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Orderly stop: a `shutdown` line, a grace period, then a kill.
    pub fn shutdown(mut self) {
        if !self.dead {
            let _ = self.send(&ToWorker::Shutdown);
            self.stdin = None;
            let end = Instant::now() + self.timeouts.grace;
            while Instant::now() < end {
                if matches!(self.child.try_wait(), Ok(Some(_))) {
                    self.dead = true;
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
