//! JSON-lines serve loop with a persistent session and cooperative cancel.

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use cfa4_audiocpp_adapter::protocol::{MAX_LINE, PROTOCOL, ToWorker, WorkerEvent};
use cfa4_audiocpp_adapter::{read_pcm, write_pcm};

use crate::mock::{MockError, run_mock};
use crate::native::NativeBackend;
use crate::sys::{NativeInput, NativeResult};

/// Serve until shutdown or EOF. Returns a process exit code.
pub fn serve<R: BufRead + Send + 'static, W: Write>(reader: R, writer: &mut W, backend: &str, shm_dir: &Path, lib: Option<&Path>, allow_crash: bool) -> i32 {
    match serve_inner(reader, writer, backend, shm_dir, lib, allow_crash) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

fn serve_inner<R: BufRead + Send + 'static, W: Write>(
    reader: R,
    writer: &mut W,
    backend: &str,
    shm_dir: &Path,
    lib: Option<&Path>,
    allow_crash: bool,
) -> Result<(), String> {
    let (tx, rx) = mpsc::channel::<Result<ToWorker, String>>();
    thread::spawn(move || {
        let mut reader = reader;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if line.len() > MAX_LINE {
                        let _ = tx.send(Err("line too large".into()));
                        break;
                    }
                    match serde_json::from_str::<ToWorker>(line.trim()) {
                        Ok(m) => {
                            if tx.send(Ok(m)).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    break;
                }
            }
        }
    });

    let mut next_id = 1u64;
    let mut loaded: HashSet<String> = HashSet::new();
    let mut native: Option<NativeBackend> = None;
    if backend == "native" {
        let Some(path) = lib else {
            write_event(writer, &error(next_id, None, None, "unavailable", "native backend needs --lib"))?;
            return Ok(());
        };
        match NativeBackend::open(path) {
            Ok(n) => native = Some(n),
            Err(e) => {
                write_event(writer, &error(next_id, None, None, "abi", e.to_string()))?;
                return Ok(());
            }
        }
    } else if backend != "mock" {
        write_event(writer, &error(next_id, None, None, "invalid", "backend must be mock or native"))?;
        return Ok(());
    }

    let delay_ms = std::env::var("CFA4_AUDIO_MOCK_DELAY_MS").ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0).min(30_000);
    let cancel = Arc::new(AtomicBool::new(false));
    let mut deferred: std::collections::VecDeque<ToWorker> = std::collections::VecDeque::new();

    loop {
        let msg = if let Some(m) = deferred.pop_front() {
            m
        } else {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(m)) => m,
                Ok(Err(e)) => {
                    write_event(writer, &error(next_id, None, None, "invalid", e))?;
                    next_id = next_id.saturating_add(1);
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        };
        match msg {
            ToWorker::Hello { id, protocol } => {
                if protocol != PROTOCOL {
                    write_event(writer, &error(nid(&mut next_id), Some(id), None, "invalid", "protocol mismatch"))?;
                } else {
                    let abi = native.as_ref().map(|_| format!("{}.{}", crate::ffi::AUDIOCPP_ABI_VERSION_MAJOR, crate::ffi::AUDIOCPP_ABI_VERSION_MINOR_MIN));
                    write_event(writer, &WorkerEvent::Ready { id: nid(&mut next_id), reply_to: id, protocol: PROTOCOL, backend: backend.into(), abi })?;
                }
            }
            ToWorker::Load { id, model_id, path, task } => {
                let p = PathBuf::from(&path);
                if !p.is_absolute() || !(p.is_file() || matches!(task.as_str(), "gen" | "dir") && p.is_dir()) {
                    write_event(writer, &error(nid(&mut next_id), Some(id), None, "model_missing", "model path must be an existing absolute file"))?;
                    continue;
                }
                if let Some(n) = native.as_mut()
                    && let Err(e) = n.load(&model_id, &p)
                {
                    write_event(writer, &error(nid(&mut next_id), Some(id), None, "model_missing", e.to_string()))?;
                    continue;
                }
                loaded.insert(model_id.clone());
                write_event(writer, &WorkerEvent::Loaded { id: nid(&mut next_id), reply_to: id, model_id })?;
            }
            ToWorker::Unload { id, model_id } => {
                loaded.remove(&model_id);
                if let Some(n) = native.as_mut() {
                    n.unload(&model_id);
                }
                write_event(writer, &WorkerEvent::Unloaded { id: nid(&mut next_id), reply_to: id, model_id })?;
            }
            ToWorker::Run { id, job_id, model_id, task, text, language, shm_in, shm_out, sample_rate, channels, options } => {
                if !loaded.contains(&model_id) {
                    write_event(writer, &error(nid(&mut next_id), Some(id), Some(job_id), "invalid", "model is not loaded"))?;
                    continue;
                }
                cancel.store(false, Ordering::SeqCst);
                // The segment's own metadata describes the input, not the message fields.
                let mut in_format = (sample_rate, channels);
                let pcm_in = if let Some(name) = shm_in.as_deref() {
                    match read_pcm(shm_dir, name) {
                        Ok((s, meta)) => {
                            in_format = (meta.sample_rate, meta.channels);
                            Some(s)
                        }
                        Err(e) => {
                            write_event(writer, &error(nid(&mut next_id), Some(id), Some(job_id), "invalid", e.to_string()))?;
                            continue;
                        }
                    }
                } else {
                    None
                };
                // A native engine decides the output format itself; the mock echoes the request.
                let mut out_format = (sample_rate, channels);
                let (in_rate, in_channels) = in_format;
                let outcome = if let Some(n) = native.as_mut() {
                    let audio = pcm_in.as_deref().map(|p| (p, in_rate as i32, i32::from(in_channels)));
                    let input = NativeInput { text: text.as_deref(), language: language.as_deref(), audio, options: Some(&options) };
                    run_native(n, &model_id, &task, input).map(|(pcm, out_text, format, json)| {
                        out_format = format.unwrap_or(out_format);
                        (pcm, out_text, json)
                    })
                } else if delay_ms == 0 {
                    match run_mock(&task, text.as_deref(), language.as_deref(), pcm_in.as_deref(), in_rate, in_channels, &cancel, 0) {
                        Ok(v) => Ok(v),
                        Err(MockError::Cancelled) => Err(RunFail::Cancelled),
                        Err(MockError::Invalid(m)) => Err(RunFail::Msg("invalid", m)),
                    }
                } else {
                    run_mock_interruptible(
                        &rx,
                        writer,
                        &mut next_id,
                        &cancel,
                        &mut deferred,
                        &task,
                        text.as_deref(),
                        language.as_deref(),
                        pcm_in.as_deref(),
                        in_rate,
                        in_channels,
                        delay_ms,
                    )
                };
                let (sample_rate, channels) = out_format;
                match outcome {
                    Ok((pcm, out_text, mut json)) => {
                        if native.is_none() && !options.is_empty() {
                            json = Some(serde_json::json!({ "options": options }));
                        }
                        let mut frames = 0u64;
                        let mut out_name = None;
                        if !pcm.is_empty()
                            && let Some(name) = shm_out.as_deref()
                        {
                            match write_pcm(shm_dir, name, &pcm, sample_rate, channels) {
                                Ok(meta) => {
                                    frames = meta.frames;
                                    out_name = Some(name.to_string());
                                }
                                Err(e) => {
                                    write_event(writer, &error(nid(&mut next_id), Some(id), Some(job_id), "invalid", e.to_string()))?;
                                    continue;
                                }
                            }
                        }
                        let event = WorkerEvent::Result {
                            id: nid(&mut next_id),
                            reply_to: id,
                            job_id: job_id.clone(),
                            shm_out: out_name,
                            frames,
                            sample_rate,
                            channels,
                            text: out_text,
                            json,
                        };
                        // A long transcript must not break the line limit of the protocol.
                        if serde_json::to_vec(&event).map_err(|e| e.to_string())?.len() >= MAX_LINE {
                            write_event(writer, &error(nid(&mut next_id), Some(id), Some(job_id), "resource", "result is too large for one message"))?;
                        } else {
                            write_event(writer, &event)?;
                        }
                    }
                    Err(RunFail::Cancelled) => {
                        write_event(writer, &WorkerEvent::Cancelled { id: nid(&mut next_id), reply_to: id, job_id })?;
                    }
                    Err(RunFail::Msg(code, message)) => {
                        write_event(writer, &error(nid(&mut next_id), Some(id), Some(job_id), code, message))?;
                    }
                    Err(RunFail::Shutdown) => return Ok(()),
                }
            }
            ToWorker::Cancel { id, job_id } => {
                cancel.store(true, Ordering::SeqCst);
                write_event(writer, &WorkerEvent::Cancelled { id: nid(&mut next_id), reply_to: id, job_id })?;
            }
            ToWorker::Shutdown { id } => {
                write_event(writer, &WorkerEvent::Bye { id: nid(&mut next_id), reply_to: id })?;
                return Ok(());
            }
            ToWorker::CrashTest { id } => {
                if allow_crash {
                    std::process::abort();
                }
                write_event(writer, &error(nid(&mut next_id), Some(id), None, "invalid", "crash test is disabled"))?;
            }
        }
    }
}

enum RunFail {
    Cancelled,
    Msg(&'static str, String),
    Shutdown,
}

/// Audio, text, the audio's sample rate and channel count (none without audio), and the
/// structured result.
type NativeOutput = (Vec<f32>, Option<String>, Option<(u32, u16)>, Option<serde_json::Value>);

fn run_native(native: &mut NativeBackend, model_id: &str, task: &str, mut input: NativeInput<'_>) -> Result<NativeOutput, RunFail> {
    if matches!(task, "tts" | "vdes" | "gen") {
        input.audio = None;
    } else {
        if input.audio.is_none() {
            return Err(RunFail::Msg("invalid", "native audio task needs PCM".into()));
        }
        input.options = None;
        if task != "align" {
            input.text = None;
        } else if input.text.is_none_or(str::is_empty) {
            return Err(RunFail::Msg("invalid", "alignment needs a transcript".into()));
        }
    }
    let result = native.run(model_id, task, &input).map_err(|e| RunFail::Msg("unavailable", e.to_string()))?;
    let format = if result.pcm.is_empty() { None } else { u32::try_from(result.sample_rate).ok().zip(u16::try_from(result.channels).ok()) };
    let json = structured(task, &result);
    Ok((result.pcm, result.text, format, json))
}

/// The same JSON shape the mock backend produces, which `audio-pipeline` reads.
fn structured(task: &str, r: &NativeResult) -> Option<serde_json::Value> {
    if matches!(task, "tts" | "vdes" | "gen") {
        return None;
    }
    let mut json = serde_json::json!({ "segments": r.segments, "words": r.words, "speaker_turns": r.speaker_turns });
    if let Some(language) = &r.language {
        json["language"] = serde_json::json!(language);
    }
    Some(json)
}

fn run_mock_interruptible<W: Write>(
    rx: &mpsc::Receiver<Result<ToWorker, String>>,
    writer: &mut W,
    next_id: &mut u64,
    cancel: &Arc<AtomicBool>,
    deferred: &mut std::collections::VecDeque<ToWorker>,
    task: &str,
    text: Option<&str>,
    language: Option<&str>,
    pcm: Option<&[f32]>,
    sample_rate: u32,
    channels: u16,
    delay_ms: u64,
) -> Result<(Vec<f32>, Option<String>, Option<serde_json::Value>), RunFail> {
    let cancel_flag = Arc::clone(cancel);
    let task_s = task.to_string();
    let text_s = text.map(str::to_string);
    let language_s = language.map(str::to_string);
    let pcm_s = pcm.map(|p| p.to_vec());
    let handle =
        thread::spawn(move || run_mock(&task_s, text_s.as_deref(), language_s.as_deref(), pcm_s.as_deref(), sample_rate, channels, &cancel_flag, delay_ms));
    loop {
        if handle.is_finished() {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Ok(ToWorker::Cancel { id, job_id })) => {
                cancel.store(true, Ordering::SeqCst);
                let _ = write_event(writer, &WorkerEvent::Cancelled { id: nid(next_id), reply_to: id, job_id });
            }
            Ok(Ok(ToWorker::Shutdown { id })) => {
                cancel.store(true, Ordering::SeqCst);
                let _ = handle.join();
                let _ = write_event(writer, &WorkerEvent::Bye { id: nid(next_id), reply_to: id });
                return Err(RunFail::Shutdown);
            }
            Ok(Ok(other)) => deferred.push_back(other),
            Ok(Err(_)) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                cancel.store(true, Ordering::SeqCst);
                break;
            }
        }
    }
    match handle.join() {
        Ok(Ok(v)) => {
            if cancel.load(Ordering::SeqCst) {
                Err(RunFail::Cancelled)
            } else {
                Ok(v)
            }
        }
        Ok(Err(MockError::Cancelled)) => Err(RunFail::Cancelled),
        Ok(Err(MockError::Invalid(m))) => Err(RunFail::Msg("invalid", m)),
        Err(_) => Err(RunFail::Msg("unavailable", "mock thread panicked".into())),
    }
}

fn nid(n: &mut u64) -> u64 {
    let id = *n;
    *n = n.saturating_add(1);
    id
}

fn error(id: u64, reply_to: Option<u64>, job_id: Option<String>, code: &str, message: impl Into<String>) -> WorkerEvent {
    WorkerEvent::Error { id, reply_to, job_id, code: code.into(), message: message.into() }
}

fn write_event<W: Write>(w: &mut W, ev: &WorkerEvent) -> Result<(), String> {
    let mut line = serde_json::to_vec(ev).map_err(|e| e.to_string())?;
    line.push(b'\n');
    w.write_all(&line).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}
