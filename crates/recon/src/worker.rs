//! The `cfa4-recon-worker`: takes one job at a time over the `cfa4-ai-workers` protocol, from a
//! COLMAP dataset to a checked splat file with its manifest (chapters 7.3 and 7.4).
//!
//! The job gets a folder of its own:
//!
//! ```text
//! <workDir>/run.json    what the run was started with, for a later restart
//!           input/      the prepared dataset; the engine may only read it
//!           engine/     the only place the engine can write
//!           result/     splat.ply and recon-manifest.json; appears complete or not at all
//! ```

use crate::ReconError;
use crate::adapter::{EngineSpec, Line, ProfileName, Settings};
use crate::confine::Access;
use crate::engine::{self, Ended, Failure, Launch};
use crate::manifest::{self, Engine, FileAxes, MANIFEST_VERSION, Measured, Output, Profile, ReconManifest, Source, UsedCamera};
use crate::ply::{SplatFile, check_splat};
use crate::prepare::{Prepared, hash, prepare};
use cfa4_ai_workers::{FailureKind, FromWorker, MAX_LINE, PROTOCOL, ToWorker};
use cfa4_spatial_model::{CoordinateFrame, FrameId, FrameKind, Unit};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufRead, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

/// Free space that must be left besides the engine's files (its caches, the manifest).
const SPARE_BYTES: u64 = 256 * 1024 * 1024;
/// How long the trial start may take. The first start on a card also tunes itself.
const TRIAL_LIMIT: Duration = Duration::from_secs(180);
const TRIAL_STEPS: u32 = 2;
const RESULT_FILE: &str = "splat.ply";

/// What the program around the worker supplies.
pub struct Host<'a> {
    /// This program; it is started again as the engine's launcher.
    pub launcher: PathBuf,
    pub engines: &'a [EngineSpec],
}

/// The `params` of a run.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Params {
    profile: ProfileName,
    // each one replaces the profile's value
    total_steps: Option<u32>,
    max_splats: Option<u32>,
    sh_degree: Option<u8>,
    max_resolution: Option<u32>,
    /// Go on from the last saved splat file in the same folder. The engine's inner state is not in
    /// that file, so this is a restart from it, not a true continuation.
    #[serde(default)]
    restart_from_saved: bool,
    /// Accept a Vulkan driver that computes on the processor (very slow; for tests).
    #[serde(default)]
    allow_software_renderer: bool,
}

/// The `input` of a run. Every path is absolute.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    /// The result's lowercase hyphenated UUID.
    result_id: String,
    /// COLMAP dataset: `images/`, `sparse/0/`, and `masks/` when there are any.
    dataset: PathBuf,
    /// An existing folder, empty or left by an earlier run of this job.
    work_dir: PathBuf,
    /// The engine's program file.
    engine: PathBuf,
    /// The nodes of the graphics cards the engine may use.
    #[serde(default)]
    gpu_devices: Vec<PathBuf>,
    vulkan_driver: Option<PathBuf>,
    /// Where the images came from, when the caller knows more than their file names.
    sources: Option<Vec<Source>>,
    /// Added by the job runner: the engine file's SHA-256 the job was recorded with.
    model_sha256: Option<String>,
    /// Added by the job runner: the user's acceptance of the engine's licence is on record.
    license_accepted: Option<bool>,
}

/// `run.json`: a restart is only allowed with exactly the same values.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Started {
    format: u32,
    engine_sha256: String,
    backend: String,
    settings: BTreeMap<String, String>,
    input_sha256: String,
}

enum End {
    Done(Value),
    Cancelled,
}

fn refuse<T>(why: impl Into<String>) -> Result<T, Failure> {
    Err((FailureKind::InvalidRequest, why.into()))
}

impl From<ReconError> for Failure {
    fn from(e: ReconError) -> Self {
        (FailureKind::InvalidRequest, e.to_string())
    }
}

fn disk(what: &'static str) -> impl FnOnce(std::io::Error) -> Failure {
    move |e| (FailureKind::InvalidRequest, format!("{what}: {e}"))
}

enum Mail {
    Message(ToWorker),
    Unreadable,
    Closed,
}

/// Reads the supervisor's lines beside the running job, so a cancel is heard at once. A closed
/// channel cancels too: nobody is left to take the result.
fn listen(mut input: impl BufRead, stop: &AtomicBool, tx: &Sender<Mail>) {
    let mut line = Vec::new();
    loop {
        line.clear();
        let mail = match (&mut input).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => Mail::Closed,
            Ok(_) if line.len() > MAX_LINE => Mail::Unreadable,
            Ok(_) => serde_json::from_slice(&line).map_or(Mail::Unreadable, Mail::Message),
        };
        stop.store(!matches!(mail, Mail::Message(ToWorker::Run { .. })), Ordering::SeqCst);
        let last = !matches!(mail, Mail::Message(_));
        if tx.send(mail).is_err() || last {
            return;
        }
    }
}

/// Serves the protocol until `shutdown` or the end of `input`. Returns the exit code: 0, 1 when the
/// answers can't be written, 2 after a line that can't be read.
pub fn serve(input: impl BufRead + Send + 'static, output: &mut impl Write, host: &Host<'_>) -> u8 {
    let mut send = |message: &FromWorker| -> bool {
        serde_json::to_string(message).map_err(std::io::Error::other).and_then(|l| writeln!(output, "{l}")).and_then(|()| output.flush()).is_ok()
    };
    if !send(&FromWorker::Ready { protocol: PROTOCOL }) {
        return 1;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = channel();
    let heard = Arc::clone(&stop);
    std::thread::spawn(move || {
        if catch_unwind(AssertUnwindSafe(|| listen(input, &heard, &tx))).is_err() {
            heard.store(true, Ordering::SeqCst);
        }
    });
    loop {
        match rx.recv() {
            Err(_) | Ok(Mail::Closed | Mail::Message(ToWorker::Shutdown)) => return 0,
            Ok(Mail::Unreadable) => return 2,
            Ok(Mail::Message(ToWorker::Cancel)) => {}
            Ok(Mail::Message(ToWorker::Run { job_id, seed, params, input })) => {
                let mut shown = 0;
                let mut progress = |permille: u32| {
                    if permille > shown {
                        shown = permille;
                        send(&FromWorker::Progress { permille });
                    }
                };
                let answer = catch_unwind(AssertUnwindSafe(|| job(host, &job_id, seed, params, input, &stop, &mut progress)));
                let answer = match answer {
                    Ok(Ok(End::Done(output))) => FromWorker::Result { output },
                    Ok(Ok(End::Cancelled)) => FromWorker::Cancelled,
                    Ok(Err((kind, message))) => FromWorker::Error { kind, message },
                    Err(_) => FromWorker::Error { kind: FailureKind::WorkerCrash, message: "the worker panicked".into() },
                };
                if !send(&answer) {
                    return 1;
                }
            }
        }
    }
}

/// The folders of one job.
struct Folders {
    run: PathBuf,
    input: PathBuf,
    engine: PathBuf,
    export: PathBuf,
    result: PathBuf,
}

fn job(host: &Host<'_>, job_id: &str, seed: u64, params: Value, input: Value, stop: &AtomicBool, progress: &mut dyn FnMut(u32)) -> Result<End, Failure> {
    let params: Params = serde_json::from_value(params).map_err(|e| (FailureKind::InvalidRequest, format!("params: {e}")))?;
    let input: Input = serde_json::from_value(input).map_err(|e| (FailureKind::InvalidRequest, format!("input: {e}")))?;
    let mut settings = params.profile.settings();
    settings.total_steps = params.total_steps.unwrap_or(settings.total_steps);
    settings.max_splats = params.max_splats.unwrap_or(settings.max_splats);
    settings.sh_degree = params.sh_degree.unwrap_or(settings.sh_degree);
    settings.max_resolution = params.max_resolution.unwrap_or(settings.max_resolution);
    settings.check()?;
    // what the manifest would refuse after an hour of training is refused now
    if let Err(why) = manifest::uuid(&input.result_id).and_then(|()| manifest::text(job_id)) {
        return refuse(format!("the result or job id is wrong: {why}"));
    }
    if let Some(bad) = input.gpu_devices.iter().find(|d| !is_card(d)) {
        return refuse(format!("{} is not a graphics card", bad.display()));
    }
    let absolute = [&input.dataset, &input.work_dir, &input.engine].into_iter().chain(&input.vulkan_driver).all(|p| p.is_absolute());
    if !absolute {
        return refuse("a path is not absolute");
    }
    let started = Instant::now();
    let real = |p: &Path, what| p.canonicalize().map_err(disk(what));
    let work = real(&input.work_dir, "the job's folder")?;
    let dataset = real(&input.dataset, "the dataset")?;
    if dataset.starts_with(&work) || work.starts_with(&dataset) {
        return refuse("the job's folder and the dataset must not lie in each other");
    }
    let program = real(&input.engine, "the engine")?;
    let sha256 = hash(&program)?;
    let Some(spec) = host.engines.iter().find(|e| e.sha256 == sha256) else {
        return Err((FailureKind::ModelIntegrity, format!("the engine is not a version CFA4 knows (SHA-256 {sha256}); it was not started")));
    };
    // what the job runner recorded and checked must be what runs here
    if input.model_sha256.as_ref().is_some_and(|recorded| *recorded != sha256) {
        return Err((FailureKind::ModelIntegrity, "the engine file changed after the job was recorded; it was not started".into()));
    }
    if input.license_accepted == Some(false) {
        return Err((FailureKind::LicenseMissing, "the engine's licence is not accepted".into()));
    }

    let at = Folders {
        run: work.join("run.json"),
        input: work.join("input"),
        engine: work.join("engine"),
        export: work.join("engine/out"),
        result: work.join("result"),
    };
    if at.result.exists() {
        return refuse("the folder already has a finished result");
    }
    let before = earlier(&work, &at)?;
    if params.restart_from_saved && before.is_none() {
        return refuse("there is no earlier run to restart from");
    }
    let saved = if params.restart_from_saved { rescue(&work, &at, spec)? } else { None };
    if params.restart_from_saved && saved.is_none() {
        return refuse("the earlier run saved no usable splat file");
    }
    // the marker goes first: only a folder that has it is ever cleaned
    if before.is_none() {
        std::fs::write(&at.run, b"{}").map_err(disk("cannot write into the job's folder"))?;
    }
    let mut old = vec![at.input.clone(), at.engine.clone(), work.join("result.partial")];
    if saved.is_none() {
        // a later restart must not find the file of a run with other settings
        old.push(work.join("saved"));
    }
    for folder in &old {
        if folder.symlink_metadata().is_ok() {
            std::fs::remove_dir_all(folder).map_err(disk("cannot clean the job's folder"))?;
        }
    }
    for folder in [&at.input, &at.export] {
        std::fs::create_dir_all(folder).map_err(disk("cannot create the job's folders"))?;
    }

    let going = || !stop.load(Ordering::SeqCst);
    let prepared = prepare(&dataset, &at.input, |done, all| {
        progress(share(done as u64, all as u64, 0, 50));
        going()
    })?;
    let Some(prepared) = prepared else { return Ok(End::Cancelled) };
    let mut switches = settings.switches(seed, prepared.dataset.points.len());
    let record =
        Started { format: 1, engine_sha256: sha256.clone(), backend: spec.backend.into(), settings: switches.clone(), input_sha256: prepared.sha256.clone() };
    if let Some((_, step)) = &saved {
        if before.flatten().as_ref() != Some(&record) {
            return refuse("the saved splat file belongs to other images, settings or another engine; start again from the beginning");
        }
        if *step >= settings.total_steps {
            return refuse("the earlier run had already reached its last step");
        }
    }
    let bytes = serde_json::to_vec_pretty(&record).map_err(|e| (FailureKind::WorkerCrash, e.to_string()))?;
    std::fs::write(&at.run, bytes).map_err(disk("cannot write into the job's folder"))?;
    // two saved files lie side by side for a moment, and a third is being written
    let needed = settings.splat_bytes().saturating_mul(3).saturating_add(SPARE_BYTES);
    let free = free_bytes(&work)?;
    if free < needed {
        return refuse(format!("not enough free space for this profile: {} MiB needed, {} MiB free", needed >> 20, free >> 20));
    }

    let access = Access { dataset: at.input.clone(), folder: at.engine.clone(), program, gpu_devices: input.gpu_devices.clone() };
    let launch = |arguments, limit| Launch { launcher: &host.launcher, spec, access: &access, arguments, vulkan_driver: input.vulkan_driver.as_deref(), limit };

    // The trial start: a version number does not tell whether this card and driver work.
    progress(50);
    let trial_out = at.engine.join("trial");
    std::fs::create_dir_all(&trial_out).map_err(disk("cannot create the job's folders"))?;
    let trial = Settings { total_steps: TRIAL_STEPS, max_splats: 1_000, sh_degree: 0, max_resolution: 64 };
    let mut trial_switches = trial.switches(seed, prepared.dataset.points.len());
    trial_switches.insert("max-frames".into(), "2".into());
    trial_switches.insert("export-every".into(), TRIAL_STEPS.to_string());
    trial_switches.insert("export-path".into(), trial_out.to_string_lossy().into_owned());
    let mut card = None;
    let ended = engine::run(&launch(spec.arguments(&trial_switches)?, Some(TRIAL_LIMIT)), |line| {
        if let Some(Line::Adapter { name, driver, software }) = line {
            if software && !params.allow_software_renderer {
                return refuse("there is no usable graphics card: the Vulkan driver computes on the processor");
            }
            card = Some((name, driver));
        }
        Ok(going())
    })?;
    if matches!(ended, Ended::Stopped) {
        return Ok(End::Cancelled);
    }
    let Some((device, driver)) = card else { return Err((FailureKind::WorkerCrash, "the engine did not say which graphics card it uses".into())) };
    exported(spec, &trial_out, TRIAL_STEPS).map_err(|(_, why)| (FailureKind::WorkerCrash, format!("the trial start failed: {why}")))?;
    let _ = std::fs::remove_dir_all(&trial_out);

    // The training.
    progress(80);
    let from = saved.as_ref().map_or(0, |(_, step)| *step);
    if let Some((file, step)) = &saved {
        std::fs::rename(file, at.input.join("init.ply")).map_err(disk("cannot use the saved splat file"))?;
        switches.insert("start-iter".into(), step.to_string());
    }
    let mut arguments = switches.clone();
    arguments.insert("export-path".into(), at.export.to_string_lossy().into_owned());
    let mut looked = Instant::now();
    let ended = engine::run(&launch(spec.arguments(&arguments)?, None), |line| {
        match line {
            Some(Line::Step(step)) => progress(share(step.saturating_sub(from).into(), (settings.total_steps - from).into(), 80, 980)),
            Some(Line::ExportFailed(step)) => {
                let full = free_bytes(&work)? < settings.splat_bytes();
                let why = if full { "the disk is full" } else { "the engine could not write its file" };
                return refuse(format!("{why} (step {step})"));
            }
            _ => {}
        }
        if looked.elapsed() > Duration::from_secs(1) {
            looked = Instant::now();
            // the engine names its steps only while it adds splats; a saved file tells one too
            if let Some(step) = thin_out(spec, &at.export) {
                progress(share(step.saturating_sub(from).into(), (settings.total_steps - from).into(), 80, 980));
            }
        }
        Ok(going())
    })?;
    let Ended::Done { peak_ram_bytes } = ended else { return Ok(End::Cancelled) };

    // The engine ends with success even when it wrote nothing, so only the file counts.
    progress(980);
    let (file, splat) = exported(spec, &at.export, settings.total_steps)?;
    let partial = work.join("result.partial");
    std::fs::create_dir(&partial).map_err(disk("cannot create the result"))?;
    std::fs::rename(&file, partial.join(RESULT_FILE)).map_err(disk("cannot move the result"))?;
    File::open(partial.join(RESULT_FILE)).and_then(|f| f.sync_all()).map_err(disk("cannot save the result"))?;
    let measured = Measured { duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX), peak_ram_bytes, peak_vram_bytes: None };
    let about = Engine {
        name: spec.name.into(),
        version: spec.version.into(),
        sha256,
        licence: spec.licence.into(),
        backend: spec.backend.into(),
        device,
        driver: (!driver.is_empty()).then_some(driver),
    };
    let record = ReconManifest {
        manifest_version: MANIFEST_VERSION,
        result_id: input.result_id,
        job_id: job_id.into(),
        cameras: cameras(&prepared),
        limitations: limitations(&prepared, &splat, &settings, from),
        sources: input.sources.unwrap_or(prepared.sources),
        world: CoordinateFrame { id: FrameId(0), kind: FrameKind::World, unit: Unit::Unscaled, parent: None },
        file_axes: FileAxes::Colmap,
        colour_space: "sRGB".into(),
        sh_degree: splat.sh_degree,
        engine: about,
        profile: Profile { name: params.profile.id().into(), settings: switches },
        seed,
        measured,
        outputs: vec![Output { file: RESULT_FILE.into(), artifact: splat.artifact.clone() }],
    };
    record.write(&partial)?;
    std::fs::rename(&partial, &at.result).map_err(disk("cannot finish the result"))?;
    let _ = File::open(&work).and_then(|f| f.sync_all());
    for folder in [&at.input, &at.engine] {
        // only leftovers now; the result is complete
        let _ = std::fs::remove_dir_all(folder);
    }
    progress(1000);
    Ok(End::Done(json!({
        "resultDir": at.result,
        "splatFile": RESULT_FILE,
        "manifestFile": manifest::FILE_NAME,
        "sha256": splat.artifact.sha256,
        "splats": splat.splats,
        "restartedFromStep": saved.map(|(_, step)| step),
    })))
}

/// `/dev/nvidia0`, `/dev/dri/renderD128` or `/dev/dri/card0`.
fn is_card(path: &Path) -> bool {
    let number = |rest: Option<&str>| rest.is_some_and(|n| !n.is_empty() && n.len() < 5 && n.bytes().all(|b| b.is_ascii_digit()));
    path.to_str().is_some_and(|p| ["/dev/nvidia", "/dev/dri/renderD", "/dev/dri/card"].iter().any(|start| number(p.strip_prefix(start))))
}

fn share(done: u64, all: u64, from: u64, to: u64) -> u32 {
    let part = done.min(all).saturating_mul(to.saturating_sub(from)).checked_div(all).unwrap_or(0);
    u32::try_from(from.saturating_add(part)).unwrap_or(1000)
}

fn free_bytes(folder: &Path) -> Result<u64, Failure> {
    let fs = rustix::fs::statvfs(folder).map_err(|e| (FailureKind::InvalidRequest, format!("cannot read the free space: {e}")))?;
    Ok(fs.f_bavail.saturating_mul(fs.f_frsize))
}

/// What an earlier run left in the folder: `None` when it is empty, `Some(None)` when the run broke
/// off before it had written down its settings. A folder with anything else is not ours.
fn earlier(work: &Path, at: &Folders) -> Result<Option<Option<Started>>, Failure> {
    let mut bytes = Vec::new();
    match File::open(&at.run) {
        Ok(f) => f.take(1 << 20).read_to_end(&mut bytes).map_err(disk("run.json"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let empty = std::fs::read_dir(work).map_err(disk("the job's folder"))?.next().is_none();
            return if empty { Ok(None) } else { refuse("the job's folder has other files in it") };
        }
        Err(e) => return Err(disk("run.json")(e)),
    };
    Ok(Some(serde_json::from_slice(&bytes).ok()))
}

/// The exported files, the latest first.
fn exports(spec: &EngineSpec, folder: &Path) -> Vec<(u32, PathBuf)> {
    let files = std::fs::read_dir(folder).into_iter().flatten().filter_map(Result::ok);
    let mut out: Vec<_> = files.filter_map(|f| Some((spec.export_step(f.file_name().to_str()?)?, f.path()))).collect();
    out.sort_unstable_by(|a, b| b.cmp(a));
    out
}

/// Keeps the two latest files: the last one may still be written, the one before it is whole.
/// Returns the latest step.
fn thin_out(spec: &EngineSpec, folder: &Path) -> Option<u32> {
    let mut files = exports(spec, folder).into_iter();
    let latest = files.next();
    for (_, old) in files.skip(1) {
        let _ = std::fs::remove_file(old);
    }
    Some(latest?.0)
}

/// Saves the latest whole splat file of an earlier run from the cleaning, with its step. A file
/// that was cut off is passed over.
fn rescue(work: &Path, at: &Folders, spec: &EngineSpec) -> Result<Option<(PathBuf, u32)>, Failure> {
    let folder = work.join("saved");
    std::fs::create_dir_all(&folder).map_err(disk("cannot keep the saved splat file"))?;
    let mut found = exports(spec, &at.export);
    found.extend(exports(spec, &folder));
    // the file a restart began with counts too, until the restart has saved one of its own
    found.sort_unstable_by(|a, b| b.cmp(a));
    for (step, path) in found {
        if check_splat(&path).is_ok() {
            let kept = folder.join(format!("export_{step}.ply"));
            if path != kept {
                std::fs::rename(&path, &kept).map_err(disk("cannot keep the saved splat file"))?;
            }
            return Ok(Some((kept, step)));
        }
    }
    Ok(None)
}

/// The file of `step`, read through and found sound.
fn exported(spec: &EngineSpec, folder: &Path, step: u32) -> Result<(PathBuf, SplatFile), Failure> {
    let broken = |why: String| (FailureKind::WorkerCrash, why);
    let Some((_, path)) = exports(spec, folder).into_iter().find(|(s, _)| *s == step) else {
        return Err(broken("the engine ended without a result".into()));
    };
    let splat = check_splat(&path).map_err(|e| broken(format!("the engine's result is damaged: {e}")))?;
    Ok((path, splat))
}

fn cameras(prepared: &Prepared) -> Vec<UsedCamera> {
    let lenses: HashMap<u32, _> = crate::colmap::cameras_by_id(&prepared.dataset);
    let used = prepared.dataset.images.iter().filter_map(|i| {
        let c = lenses.get(&i.camera)?;
        let (width, height, fx, fy, cx, cy) = (c.width, c.height, c.fx, c.fy, c.cx, c.cy);
        Some(UsedCamera { image: i.name.clone(), width, height, fx, fy, cx, cy, pose: i.pose.to_world(), camera_id: None })
    });
    used.collect()
}

fn limitations(prepared: &Prepared, splat: &SplatFile, settings: &Settings, from: u32) -> Vec<String> {
    let mut out = vec!["The size of the scene is not known: distances have no unit.".to_owned()];
    if from > 0 {
        out.push(format!("Restarted from the splat file saved at step {from}; the result can differ from an uninterrupted run."));
    }
    if prepared.undistorted > 0 {
        out.push(format!("The lens distortion of {} images was taken out before the training.", prepared.undistorted));
    }
    if splat.splats > u64::from(settings.max_splats) {
        out.push("The engine wrote more splats than the limit.".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_graphics_cards_are_opened() {
        for good in ["/dev/nvidia0", "/dev/nvidia12", "/dev/dri/renderD128", "/dev/dri/card1"] {
            assert!(is_card(Path::new(good)), "{good}");
        }
        for bad in ["/dev/nvidia", "/dev/nvidiactl", "/dev/sda", "/dev/dri", "/dev/dri/../sda", "/dev/nvidia0/..", "/home/a", ""] {
            assert!(!is_card(Path::new(bad)), "{bad}");
        }
    }

    #[test]
    fn progress_stays_in_its_part() {
        assert_eq!([share(0, 10, 80, 980), share(5, 10, 80, 980), share(99, 10, 80, 980), share(1, 0, 0, 50)], [80, 530, 980, 0]);
    }
}
