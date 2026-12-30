//! One engine process: started through the launcher, watched, and ended.

use crate::adapter::{EngineSpec, Line};
use crate::confine::{Access, EXIT_REFUSED};
use cfa4_ai_workers::FailureKind;
use rustix::process::{Pid, Signal, kill_process_group};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(50);
/// Longest output line that is looked at; the rest of a longer one is thrown away.
const MAX_LINE: u64 = 16 * 1024;

pub(crate) struct Launch<'a> {
    pub launcher: &'a Path,
    pub spec: &'a EngineSpec,
    pub access: &'a Access,
    pub arguments: Vec<String>,
    /// Restricts the Vulkan loader to this driver file.
    pub vulkan_driver: Option<&'a Path>,
    pub limit: Option<Duration>,
}

/// How the engine ended when nothing went wrong.
pub(crate) enum Ended {
    Done { peak_ram_bytes: Option<u64> },
    Stopped,
}

pub(crate) type Failure = (FailureKind, String);

/// Kills the engine's whole process group when it is dropped, whatever the reason.
struct Running(Child);

impl Running {
    fn kill(&mut self) {
        if let Some(group) = i32::try_from(self.0.id()).ok().and_then(Pid::from_raw)
            && matches!(self.0.try_wait(), Ok(None))
        {
            let _ = kill_process_group(group, Signal::KILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Runs the engine to its end. `tick` is called for every line that means something and at least
/// every [`POLL`]; `Ok(false)` stops the engine.
pub(crate) fn run(launch: &Launch<'_>, mut tick: impl FnMut(Option<Line>) -> Result<bool, Failure>) -> Result<Ended, Failure> {
    let folder = &launch.access.folder;
    let crash = |why: String| (FailureKind::WorkerCrash, why);
    let mut command = Command::new(launch.launcher);
    command.args(launch.access.launcher_args()).arg(&launch.access.dataset).args(&launch.arguments).current_dir(folder).process_group(0);
    command.env_clear().env("PATH", "/usr/bin:/bin").env("LANG", "C.UTF-8").env("RUST_LOG", launch.spec.log);
    for (name, part) in [("HOME", "home"), ("XDG_CACHE_HOME", "home/cache"), ("TMPDIR", "tmp")] {
        let path: PathBuf = folder.join(part);
        std::fs::create_dir_all(&path).map_err(|e| crash(format!("cannot create the engine's folder: {e}")))?;
        command.env(name, path);
    }
    // Brush's tuning cache goes to `target/` beside the nearest `Cargo.toml` above, wherever that is;
    // an empty one here keeps it in the engine's own folder.
    std::fs::write(folder.join("Cargo.toml"), b"").map_err(|e| crash(format!("cannot write into the engine's folder: {e}")))?;
    if let Some(driver) = launch.vulkan_driver {
        command.env("VK_DRIVER_FILES", driver);
    }
    let child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut engine = Running(child.map_err(|e| crash(format!("cannot start the engine launcher: {e}")))?);
    let (tx, rx) = sync_channel(256);
    if let Some(out) = engine.0.stdout.take() {
        read_lines(out, false, tx.clone());
    }
    if let Some(err) = engine.0.stderr.take() {
        read_lines(err, true, tx);
    }

    let (started, mut looked) = (Instant::now(), None::<Instant>);
    let (mut last_words, mut failing, mut no_memory, mut peak) = (String::new(), false, false, None);
    loop {
        let line = match rx.recv_timeout(POLL) {
            Ok((is_error, text)) => {
                let lower = text.to_ascii_lowercase();
                no_memory |= lower.contains("out of memory") || lower.contains("outofmemory") || lower.contains("not enough memory");
                if is_error && !text.trim().is_empty() && !lower.starts_with("note:") {
                    // the reason starts at the first of these lines; anything before it is only a warning
                    if !failing && (lower.starts_with("error:") || lower.contains("panicked at")) {
                        failing = true;
                        last_words.clear();
                    }
                    if !failing {
                        last_words.clear();
                    }
                    if last_words.len() < 1000 {
                        last_words.push_str(text.trim());
                        last_words.push(' ');
                    }
                }
                launch.spec.read_line(&text)
            }
            Err(RecvTimeoutError::Timeout) => None,
            // both pipes are closed: the engine is ending
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if !tick(line)? {
            engine.kill();
            return Ok(Ended::Stopped);
        }
        if launch.limit.is_some_and(|l| started.elapsed() > l) {
            engine.kill();
            return Err((FailureKind::Timeout, "the engine did not finish its trial start in time".into()));
        }
        if looked.is_none_or(|t| t.elapsed() > Duration::from_millis(500)) {
            looked = Some(Instant::now());
            peak = peak_ram(engine.0.id()).max(peak);
        }
    }
    let end = Instant::now() + Duration::from_secs(10);
    let status = loop {
        match engine.0.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => std::thread::sleep(POLL),
            _ => return Err(crash("the engine closed its output but did not end".into())),
        }
    };
    if status.success() {
        return Ok(Ended::Done { peak_ram_bytes: peak });
    }
    let words = tidy(&last_words, launch.access);
    Err(if no_memory || status.signal() == Some(9) {
        (FailureKind::OutOfMemory, "the engine ran out of memory; choose the memory-saving profile".into())
    } else if status.code() == Some(i32::from(EXIT_REFUSED)) {
        (FailureKind::SecurityRejected, words)
    } else if last_words.contains("No possible adapter") || last_words.contains("NotFound {") {
        (FailureKind::InvalidRequest, "the engine found no Vulkan graphics card it can use".into())
    } else {
        crash(format!("the engine failed ({status}): {words}"))
    })
}

/// Shortens an engine message and takes the folder names out of it.
fn tidy(words: &str, access: &Access) -> String {
    let mut out = words.trim().to_owned();
    for path in [&access.dataset, &access.folder] {
        out = out.replace(&*path.to_string_lossy(), "…");
    }
    out.chars().filter(|c| !c.is_control()).take(300).collect()
}

fn read_lines(pipe: impl Read + Send + 'static, is_error: bool, tx: SyncSender<(bool, String)>) {
    std::thread::spawn(move || {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let (mut pipe, mut line) = (BufReader::new(pipe), Vec::new());
            loop {
                line.clear();
                match (&mut pipe).take(MAX_LINE).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                let whole = line.ends_with(b"\n");
                if tx.send((is_error, String::from_utf8_lossy(&line).trim_end().to_owned())).is_err() {
                    return;
                }
                if !whole && skip_line(&mut pipe).is_err() {
                    return;
                }
            }
        }));
    });
}

fn skip_line(pipe: &mut impl BufRead) -> std::io::Result<()> {
    loop {
        let (used, found) = match pipe.fill_buf()? {
            [] => return Ok(()),
            data => data.iter().position(|b| *b == b'\n').map_or((data.len(), false), |i| (i + 1, true)),
        };
        pipe.consume(used);
        if found {
            return Ok(());
        }
    }
}

fn peak_ram(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kib: u64 = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?.split_whitespace().next()?.parse().ok()?;
    kib.checked_mul(1024)
}
