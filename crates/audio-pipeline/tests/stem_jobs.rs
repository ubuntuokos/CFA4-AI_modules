//! Model packages and the job runner (master plan 18, S3). No model is downloaded: the packages are
//! installed from small stand-in files, and the runner talks to a stand-in worker written here.
//! With `CFA4_PYTORCH_PYTHON` set, the real worker also reads a request of the runner.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cfa4_ai_models::convert::Converted;
use cfa4_ai_models::sha256_file;
use cfa4_ai_workers::WorkerCommand;
use cfa4_audio_pipeline::{
    AudioStemKind, StemDevice, StemError, StemInput, StemModel, StemOperation, StemProfile, StemQuality, StemRequest, StemRunner, install_stem_package,
    load_stem_package,
};
use cfa4_audiocpp_adapter::HardwareSnapshot;

const GIB: u64 = 1024 * 1024 * 1024;
const HARDWARE: HardwareSnapshot = HardwareSnapshot { ram_bytes: 64 * GIB, vram_bytes: Some(16 * GIB) };

/// Conversions as `models.convert` leaves them: the pinned source hash, a stand-in output.
fn conversions(dir: &Path, model: StemModel) -> Vec<Converted> {
    model
        .source_files()
        .iter()
        .map(|source| {
            let output = dir.join(format!("{}.safetensors", source.name));
            fs::write(&output, source.name).unwrap();
            let (sha256, size_bytes) = sha256_file(&output).unwrap();
            let source_sha256 = serde_json::from_value(serde_json::json!(source.sha256)).unwrap();
            Converted { output, source_sha256, sha256, size_bytes, tensors: 1, shared: Vec::new(), dropped: Vec::new(), torch: "2.14.1".into() }
        })
        .collect()
}

#[test]
fn the_pinned_files_are_well_formed() {
    for model in [StemModel::V1Large, StemModel::V1Small, StemModel::DereverbV1Large] {
        assert_eq!(model.source_files().len(), model.separator_stems().len() + 1);
        for f in model.source_files() {
            assert!(f.sha256.len() == 64 && f.sha256.starts_with(&f.name[f.name.len() - 11..f.name.len() - 3]), "{}", f.name);
            assert!(f.url().contains("/resolve/42d524af"), "the revision is pinned");
        }
    }
}

#[test]
fn a_package_is_installed_from_its_own_conversions_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("models");
    let model = StemModel::V1Large;
    assert!(matches!(load_stem_package(&root, model), Err(StemError::ModelMissing(_))));

    let mut done = conversions(tmp.path(), model);
    let mut other = conversions(tmp.path(), StemModel::V1Small);
    assert!(install_stem_package(&root, model, &done[..3]).is_err(), "a file is missing");
    let stranger = std::mem::replace(&mut done[3], other.remove(0));
    assert!(matches!(install_stem_package(&root, model, &done), Err(StemError::ModelMissing(_))), "another model's file");
    done[3] = stranger;

    done.reverse(); // any order
    let installed = install_stem_package(&root, model, &done).unwrap();
    assert_eq!(installed.separators.len(), 3);
    assert_eq!(fs::read(&installed.encoder.path).unwrap(), model.source_files()[0].name.as_bytes());
    assert_eq!(load_stem_package(&root, model).unwrap(), installed);
    assert!(install_stem_package(&root, model, &done).is_err(), "nothing is replaced");

    fs::write(&installed.encoder.path, b"x").unwrap();
    assert!(matches!(load_stem_package(&root, model), Err(StemError::ModelIntegrity(_))));
}

#[test]
fn a_changed_conversion_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("models");
    let done = conversions(tmp.path(), StemModel::V1Small);
    fs::write(&done[1].output, b"changed after the check").unwrap();
    assert!(matches!(install_stem_package(&root, StemModel::V1Small, &done), Err(StemError::ModelIntegrity(_))));
    assert_eq!(fs::read_dir(root.join("stem-fission")).unwrap().count(), 0);
}

/// A stand-in worker: writes silent stems, or misbehaves as `FAKE` says.
const WORKER: &str = r#"
import hashlib, json, os, sys
def send(m): print(json.dumps(m), flush=True)
send({"type": "ready", "protocol": 1})
mode = os.environ.get("FAKE", "ok")
for line in sys.stdin:
    msg = json.loads(line)
    if msg["type"] != "run":
        if msg["type"] == "cancel": send({"type": "cancelled"})
        if msg["type"] == "shutdown": break
        continue
    folder, req = msg["params"]["jobDir"], msg["input"]
    size = req["input"]["frames"] * req["input"]["channels"] * 4
    if mode == "wait":
        send({"type": "progress", "permille": 1})
        continue
    os.mkdir(os.path.join(folder, "scratch-1"))
    outputs = []
    for stem in req["stems"]:
        with open(os.path.join(folder, stem + ".f32"), "wb") as f: f.write(bytes(size))
        sha = hashlib.sha256(bytes(size)).hexdigest()
        if mode == "lie": sha = "0" * 64
        outputs.append({"stem": stem, "file": stem + ".f32", "sha256": sha, "frames": req["input"]["frames"],
                        "sampleRate": req["input"]["sampleRate"], "channels": req["input"]["channels"]})
    if mode == "crash": os._exit(3)
    send({"type": "result", "output": {"jobId": req["jobId"], "device": req["device"], "runtimeVersion": "torch-fake", "outputs": outputs}})
"#;

struct Job {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    script: PathBuf,
    request: StemRequest,
}

fn job() -> Job {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("job");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("input.f32"), vec![0u8; 800]).unwrap();
    let script = tmp.path().join("worker.py");
    fs::write(&script, WORKER).unwrap();
    let (sha, _) = sha256_file(&dir.join("input.f32")).unwrap();
    let conv = conversions(tmp.path(), StemModel::V1Large);
    let package = install_stem_package(&tmp.path().join("models"), StemModel::V1Large, &conv).unwrap();
    let request = StemRequest {
        job_id: "job-1".into(),
        operation: StemOperation::Separate,
        profile: StemProfile::Balanced,
        quality: StemQuality::Medium,
        device: StemDevice::Cuda(0),
        package,
        license_accepted: true,
        input: StemInput {
            file: "input.f32".into(),
            sha256: sha.as_str().into(),
            source_sha256: sha.as_str().into(),
            sample_rate: 48_000,
            channels: 2,
            frames: 100,
        },
        stems: vec![AudioStemKind::Vocals, AudioStemKind::Other],
    };
    Job { _tmp: tmp, dir, script, request }
}

fn runner(job: &Job, mode: &str) -> StemRunner {
    let command = WorkerCommand { program: "python3".into(), args: vec![job.script.to_string_lossy().into_owned()], env: vec![("FAKE".into(), mode.into())] };
    StemRunner { command, ready: Duration::from_secs(60) }
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

#[test]
fn a_job_gives_checked_stems_and_provenance() {
    let job = job();
    let done = runner(&job, "ok").run(&job.request, &job.dir, HARDWARE, GIB, &AtomicBool::new(false), |_| {}).unwrap();
    assert_eq!(done.response.outputs.len(), 2);
    assert_eq!(done.provenance.model_id, "stem-fission-v1-large");
    assert_eq!(done.provenance.runtime_version, "torch-fake");
    assert_eq!(files(&job.dir), ["input.f32", "other.f32", "vocals.f32"]);
    // the names are taken now
    let again = runner(&job, "ok").run(&job.request, &job.dir, HARDWARE, GIB, &AtomicBool::new(false), |_| {});
    assert!(matches!(again, Err(StemError::Invalid(_))));
    assert_eq!(files(&job.dir).len(), 3, "the earlier stems stay");
}

#[test]
fn a_failed_job_leaves_only_the_input() {
    for (mode, want) in [("lie", "content"), ("crash", "crash")] {
        let job = job();
        let err = runner(&job, mode).run(&job.request, &job.dir, HARDWARE, GIB, &AtomicBool::new(false), |_| {}).unwrap_err();
        assert!(err.to_string().contains(want), "{mode}: {err}");
        assert_eq!(files(&job.dir), ["input.f32"], "{mode}");
    }
}

#[test]
fn a_cancel_reaches_the_worker_and_a_small_machine_is_refused_before_it_starts() {
    let job = job();
    let cancel = AtomicBool::new(false);
    let got = runner(&job, "wait").run(&job.request, &job.dir, HARDWARE, GIB, &cancel, |_| cancel.store(true, Ordering::SeqCst));
    assert_eq!(got.unwrap_err(), StemError::Cancelled);
    assert_eq!(files(&job.dir), ["input.f32"]);
    let small = HardwareSnapshot { ram_bytes: 64 * GIB, vram_bytes: Some(8 * GIB) };
    let got = runner(&job, "ok").run(&job.request, &job.dir, small, GIB, &AtomicBool::new(false), |_| {});
    assert!(matches!(got, Err(StemError::OutOfMemory(_))));
}

#[test]
fn the_real_worker_reads_the_runners_request() {
    let Ok(python) = std::env::var("CFA4_PYTORCH_PYTHON") else {
        eprintln!("skipped: CFA4_PYTORCH_PYTHON is not set");
        return;
    };
    let mut job = job();
    job.request.device = StemDevice::Cpu;
    // the stand-in model files are not SafeTensors: the worker must get as far as loading them
    let pkg: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "..", "workers", "pytorch"].iter().collect();
    let runner = StemRunner {
        command: WorkerCommand {
            program: python.into(),
            args: vec!["-m".into(), "cfa4_pytorch_worker".into()],
            env: vec![("PYTHONPATH".into(), pkg.to_string_lossy().into_owned())],
        },
        ready: Duration::from_secs(120),
    };
    let err = runner.run(&job.request, &job.dir, HARDWARE, GIB, &AtomicBool::new(false), |_| {}).unwrap_err();
    assert!(matches!(err, StemError::ModelIntegrity(_)), "{err}");
    assert_eq!(files(&job.dir), ["input.f32"]);
}
