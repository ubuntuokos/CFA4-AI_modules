// SPDX-License-Identifier: GPL-3.0-or-later
//! `cfa4-music-generate`: one music generation job for the Music Studio panel. The result is a new
//! version of the project with a new audio asset; no earlier version or asset changes (MC-06).
//! The model is a directory the user installed; nothing is downloaded (MC-08).
//!
//! ```text
//! cfa4-music-generate --model DIR --library libaudiocpp.so --worker PATH PACKAGE   (stdin JSON)
//! stdin: {"prompt": "...", "durationSeconds": 60, "seed": 1}   (the last two are optional)
//! ```
//!
//! Lyrics, tempo and key come from the current version. Success: `{"ok":true,"project":{...}}`.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing))]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cfa4_ai_runtime_api::{
    BackendKind, DevicePreference, HardwareProvider, InferenceInput, InferenceOptions, InferenceRequest, InferenceRuntime, InferenceTask, ResourcePolicy,
    RuntimeConfig,
};
use cfa4_audiocpp_adapter::{AUDIOCPP_GIT_COMMIT, AudioRuntime, AudioRuntimeConfig, HardwareSnapshot, SHM_DIR, WorkerBackend, read_pcm, shm_path};
use cfa4_music_compose::{Asset, AssetKind, Generation, MusicProject, MusicVersion, open, save, wav24_header, wav24_sample};
use cfa4_tasks::CompositeHardwareProvider;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

const MAX_INPUT: u64 = 64 * 1024;
/// ACE-Step makes at most ten minutes in one job.
const MAX_SECONDS: u32 = 600;
const MODEL: &str = "music";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Ask {
    prompt: String,
    duration_seconds: Option<u32>,
    seed: Option<u32>,
}

#[derive(Debug, Default)]
struct Args {
    model: PathBuf,
    worker: PathBuf,
    library: Option<PathBuf>,
    mock: bool,
    package: PathBuf,
}

fn parse_args(mut raw: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args::default();
    while let Some(arg) = raw.next() {
        let mut value = || raw.next().map(PathBuf::from).ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--model" => args.model = value()?,
            "--worker" => args.worker = value()?,
            "--library" => args.library = Some(value()?),
            "--mock" => args.mock = true, // test tones instead of a model
            _ if arg.starts_with("--") => return Err(format!("unknown argument: {arg}")),
            _ => args.package = arg.into(),
        }
    }
    if args.package.as_os_str().is_empty() || !args.model.is_absolute() || !args.worker.is_absolute() {
        return Err("needs --model DIR and --worker PATH (absolute) and a project file".into());
    }
    if !args.mock && !args.library.as_deref().is_some_and(Path::is_absolute) {
        return Err("needs --library with the absolute path of libaudiocpp".into());
    }
    Ok(args)
}

/// RAM and the largest graphics memory of this computer (sysfs, NVML).
async fn hardware() -> Result<HardwareSnapshot, String> {
    let mut snapshot = HardwareSnapshot::from_proc_meminfo().map_err(|e| e.to_string())?;
    let provider = CompositeHardwareProvider::with_nvml_probe("/".into(), cfa4_platform::nvml::probe);
    let found = provider.probe().await.map_err(|e| e.to_string())?;
    snapshot.vram_bytes = found.devices.iter().filter_map(|d| d.memory.dedicated_vram_total_bytes).max();
    Ok(snapshot)
}

/// The request options that the project's current version gives to the model.
fn options(version: Option<&MusicVersion>, duration: Option<u32>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(v) = version {
        if !v.lyrics.trim().is_empty() {
            out.insert("lyrics".into(), v.lyrics.clone());
        }
        out.insert("bpm".into(), (v.tempo_milli_bpm.saturating_add(500) / 1000).to_string());
        if !v.key.trim().is_empty() {
            out.insert("keyscale".into(), v.key.clone());
        }
    }
    if let Some(seconds) = duration {
        out.insert("duration_seconds".into(), seconds.to_string());
    }
    out
}

/// Runs the model and returns the sound as a 24 bit WAV file.
async fn synthesize(args: &Args, ask: &Ask, seed: u32, options: &BTreeMap<String, String>) -> Result<Vec<u8>, String> {
    let hardware = if args.mock {
        // The mock runs no model, so there is nothing to admit.
        HardwareSnapshot { ram_bytes: u64::MAX, vram_bytes: Some(u64::MAX) }
    } else {
        hardware().await?
    };
    let text = |e: cfa4_ai_runtime_api::RuntimeError| e.to_string();
    let runtime = AudioRuntime::new(AudioRuntimeConfig {
        worker_bin: args.worker.clone(),
        backend: if args.mock { WorkerBackend::Mock } else { WorkerBackend::Native },
        library: args.library.clone(),
        shm_dir: SHM_DIR.into(),
        hardware,
        startup_timeout: Duration::from_secs(30),
    })
    .map_err(text)?;
    runtime
        .start(RuntimeConfig {
            enabled: true,
            allowed_backends: vec![BackendKind::Cpu],
            default_device: None,
            max_parallel_jobs: 1,
            max_resident_models: 1,
            memory_reserve_percent: 10,
            allow_cpu_fallback: true,
            local_only: true,
            startup_timeout: Duration::from_secs(30),
            shutdown_timeout: Duration::from_secs(10),
        })
        .await
        .map_err(text)?;
    let model = MODEL.to_string();
    runtime.register_generation_path(model.clone(), args.model.clone()).await.map_err(text)?;
    runtime.load_model(&model, None, CancellationToken::new()).await.map_err(text)?;
    let job = format!("music-{}-{seed}", std::process::id());
    let request = InferenceRequest {
        job_id: job.clone(),
        model_id: model,
        task: InferenceTask::AudioGeneration,
        input: InferenceInput::Structured { payload: json!({ "text": ask.prompt, "options": options }) },
        options: InferenceOptions {
            max_output_tokens: None,
            temperature: None,
            top_p: None,
            seed: Some(u64::from(seed)),
            stop_sequences: Vec::new(),
            stream: false,
            structured_output_schema: None,
        },
        device_preference: DevicePreference::Auto,
        resource_policy: ResourcePolicy::Interactive,
        deadline_ms: None,
        trace_id: job.clone(),
    };
    let done = runtime.submit(request, CancellationToken::new()).await;
    let name = format!("cfa4-ai-out-{job}");
    let sound = read_pcm(Path::new(SHM_DIR), &name);
    // The shared memory files are removed whatever happened.
    if let Ok(path) = shm_path(Path::new(SHM_DIR), &name) {
        let mut meta = path.clone().into_os_string();
        meta.push(".meta.json");
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(meta);
    }
    let _ = runtime.shutdown().await;
    done.map_err(text)?;
    let (samples, meta) = sound.map_err(|e| format!("the model gave no sound: {e}"))?;
    if samples.is_empty() {
        return Err("the model gave no sound".into());
    }
    let data = samples.len().checked_mul(3).and_then(|n| u32::try_from(n).ok()).filter(|n| *n <= u32::MAX - 37);
    let data = data.ok_or("the sound is too long for a WAV file")?;
    let mut wav = wav24_header(meta.sample_rate, meta.channels, data);
    wav.extend(samples.iter().flat_map(|s| wav24_sample(*s)));
    if data % 2 == 1 {
        wav.push(0);
    }
    Ok(wav)
}

/// Adds the sound and the record of how it was made as a new version.
fn record(project: &mut MusicProject, asset: &Asset, generation: Generation) -> Result<(), String> {
    project.add_asset(asset.clone()).map_err(|e| e.to_string())?;
    let mut version = project.current().cloned().unwrap_or(MusicVersion {
        id: 0,
        parent: None,
        label: String::new(),
        tempo_milli_bpm: 120_000,
        key: String::new(),
        lyrics: String::new(),
        sections: Vec::new(),
        tracks: Vec::new(),
        mix_effects: Vec::new(),
        target_loudness_milli_lufs: None,
        master: None,
        generation: None,
    });
    version.label = "AI".into();
    version.master = Some(asset.sha256.clone());
    version.generation = Some(generation);
    project.add_version(version).map_err(|e| e.to_string())?;
    Ok(())
}

async fn run(args: &Args, ask: Ask) -> Result<MusicProject, String> {
    if ask.prompt.trim().is_empty() {
        return Err("describe the music first".into());
    }
    if ask.duration_seconds.is_some_and(|s| !(1..=MAX_SECONDS).contains(&s)) {
        return Err(format!("the length is 1 to {MAX_SECONDS} seconds"));
    }
    if !args.model.is_dir() && !args.model.is_file() {
        return Err("the model is not installed at the given place".into());
    }
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    // Read first, so a bad project is refused before the model runs.
    let (mut project, mut files) = open(&args.package, &scratch.path().join("assets")).map_err(|e| e.to_string())?;
    let seed = ask.seed.unwrap_or_else(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() ^ d.as_secs() as u32));
    let mut params = options(project.current(), ask.duration_seconds);
    let wav = synthesize(args, &ask, seed, &params).await?;

    let sha256: String = Sha256::digest(&wav).iter().map(|b| format!("{b:02x}")).collect();
    let file = scratch.path().join("generated.wav");
    std::fs::write(&file, &wav).map_err(|e| e.to_string())?;
    let next = project.versions().iter().map(|v| v.id).max().unwrap_or(0).saturating_add(1);
    let asset = Asset { sha256: sha256.clone(), kind: AssetKind::Audio, bytes: wav.len() as u64, name: format!("generated-{next}.wav") };
    params.insert("runtime".into(), format!("audio.cpp {AUDIOCPP_GIT_COMMIT}"));
    let model_id = args.model.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let generation = Generation { prompt: ask.prompt.clone(), model_id, model_version: String::new(), seed: u64::from(seed), params };
    record(&mut project, &asset, generation)?;
    files.insert(sha256, file);
    save(&args.package, &project, &files).map_err(|e| e.to_string())?;
    Ok(project)
}

fn main() -> ExitCode {
    let result = parse_args(std::env::args().skip(1)).and_then(|args| {
        let mut text = String::new();
        std::io::stdin().lock().take(MAX_INPUT).read_to_string(&mut text).map_err(|e| e.to_string())?;
        let ask: Ask = serde_json::from_str(&text).map_err(|e| format!("bad request: {e}"))?;
        let tokio = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        tokio.block_on(run(&args, ask))
    });
    let (reply, exit) = match result {
        Ok(project) => (json!({"ok": true, "project": project}), ExitCode::SUCCESS),
        Err(message) => (json!({"ok": false, "error": {"code": "GENERATE", "message": message}}), ExitCode::FAILURE),
    };
    if writeln!(std::io::stdout().lock(), "{reply}").is_err() {
        return ExitCode::FAILURE;
    }
    exit
}
