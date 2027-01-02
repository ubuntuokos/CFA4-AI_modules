//! The three Stem Fission packages with the real weights (master plan 18, S3): convert, install
//! into a throw-away store, run one job each. Nothing is downloaded: it reads the files the user
//! has downloaded, and running it is the user's decision (the weights are MIT).
//!
//! Test models live in one place on the reference machine (owner decision 2027-01-02):
//! `/opt/AI-modells/CFA4`, and only model files go there. The weights are read from its
//! `stem-fission` folder (`CFA4_STEM_WEIGHTS` overrides). Everything the run writes (15 GB free,
//! removed per model) goes under the cargo target folder (`CFA4_STEM_WORK` overrides).
//!
//! Skipped unless the weights folder is there and these are set (absolute paths):
//! `CFA4_PYTORCH_PYTHON` (`<venv>/bin/python` of `workers/pytorch`) and `CFA4_CONVERT_LAUNCHER`
//! (`cfa4-convert-launch`). `CFA4_STEM_DEVICE` defaults to `cuda:0`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use cfa4_ai_models::convert::Converter;
use cfa4_ai_models::sha256_file;
use cfa4_ai_workers::WorkerCommand;
use cfa4_audio_pipeline::{
    StemDevice, StemInput, StemModel, StemModelFile, StemModelPackage, StemProfile, StemQuality, StemRequest, StemRunner, StemSeparatorFile,
    install_stem_package,
};
use cfa4_audiocpp_adapter::HardwareSnapshot;

const GIB: u64 = 1024 * 1024 * 1024;
/// Where test models are kept; only model files go there.
const MODELS_HOME: &str = "/opt/AI-modells/CFA4";
/// The reference machine's compute card (RTX A4000).
const HARDWARE: HardwareSnapshot = HardwareSnapshot { ram_bytes: 64 * GIB, vram_bytes: Some(16 * GIB) };
const MODELS: [StemModel; 3] = [StemModel::V1Small, StemModel::V1Large, StemModel::DereverbV1Large];
const RATE: u32 = 44_100;
const SECONDS: u64 = 30;

/// A stereo test mix: a tone, a pulse and noise.
fn test_mix(path: &Path) -> u64 {
    let frames = u64::from(RATE) * SECONDS;
    let mut seed = 1_u32;
    let mut bytes = Vec::new();
    for i in 0..frames {
        let t = i as f32 / RATE as f32;
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (seed >> 16) as f32 / 65_536.0 - 0.5;
        let beat = if i % u64::from(RATE / 2) < 2_000 { noise } else { 0.0 };
        let sample = 0.2 * (t * 440.0 * std::f32::consts::TAU).sin() + 0.3 * beat + 0.02 * noise;
        bytes.extend_from_slice(&sample.to_le_bytes());
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
    frames
}

fn request(package: StemModelPackage, input: &Path, frames: u64, device: StemDevice) -> StemRequest {
    let (sha256, _) = sha256_file(input).unwrap();
    let model = package.model;
    StemRequest {
        job_id: format!("real-{}", model.id()),
        operation: model.operation(),
        profile: StemProfile::Balanced,
        quality: StemQuality::Medium,
        device,
        stems: model.separator_stems().concat(),
        package,
        license_accepted: true,
        input: StemInput {
            file: "input.f32".into(),
            sha256: sha256.as_str().into(),
            source_sha256: sha256.as_str().into(),
            sample_rate: RATE,
            channels: 2,
            frames,
        },
    }
}

#[test]
fn the_requests_of_the_real_run_are_valid() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("input.f32");
    let frames = test_mix(&input);
    let file = || StemModelFile { path: "/m".into(), sha256: "0".repeat(64) };
    for model in MODELS {
        let separators = model.separator_stems().iter().map(|s| StemSeparatorFile { path: "/m".into(), sha256: "0".repeat(64), stems: s.to_vec() });
        let package = StemModelPackage { model, encoder: file(), separators: separators.collect() };
        request(package, &input, frames, StemDevice::Cuda(0)).validate().unwrap();
    }
}

#[test]
fn the_downloaded_weights_convert_install_and_run() {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let weights = var("CFA4_STEM_WEIGHTS").unwrap_or_else(|| Path::new(MODELS_HOME).join("stem-fission"));
    let work = var("CFA4_STEM_WORK").unwrap_or_else(|| Path::new(env!("CARGO_TARGET_TMPDIR")).join("stem-real-weights"));
    let (true, Some(python), Some(launcher)) = (weights.is_dir(), var("CFA4_PYTORCH_PYTHON"), var("CFA4_CONVERT_LAUNCHER")) else {
        eprintln!("skipped: no weights in {} or the environment is not given", weights.display());
        return;
    };
    let device = std::env::var("CFA4_STEM_DEVICE").unwrap_or_else(|_| "cuda:0".into());
    let device = StemDevice::try_from(device).unwrap();
    fs::create_dir_all(&work).unwrap();
    let converter = Converter { launcher, python: python.clone(), timeout: Duration::from_secs(3600) };
    let pkg: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "..", "workers", "pytorch"].iter().collect();
    let runner = StemRunner {
        command: WorkerCommand {
            program: python,
            args: vec!["-m".into(), "cfa4_pytorch_worker".into()],
            env: vec![("PYTHONPATH".into(), pkg.to_string_lossy().into_owned())],
        },
        ready: Duration::from_secs(300),
    };
    for model in MODELS {
        // removed when the model is done, also on a failure
        let tmp = tempfile::tempdir_in(&work).unwrap();
        let started = Instant::now();
        let mut done = Vec::new();
        for (i, source) in model.source_files().iter().enumerate() {
            let dir = tmp.path().join(format!("convert-{i}"));
            fs::create_dir(&dir).unwrap();
            let converted = converter.convert(&weights.join(source.name), &dir).unwrap_or_else(|e| panic!("{}: {e}", source.name));
            assert_eq!(converted.source_sha256.as_str(), source.sha256, "{}", source.name);
            done.push(converted);
        }
        let package = install_stem_package(&tmp.path().join("models"), model, &done).unwrap();
        println!("{}: converted and installed in {:?}", model.id(), started.elapsed());

        let job = tmp.path().join("job");
        fs::create_dir(&job).unwrap();
        let frames = test_mix(&job.join("input.f32"));
        let request = request(package, &job.join("input.f32"), frames, device);
        let started = Instant::now();
        let run = runner.run(&request, &job, HARDWARE, 15 * GIB, &AtomicBool::new(false), |_| {}).unwrap_or_else(|e| panic!("{}: {e}", model.id()));
        println!("{}: {SECONDS} s of audio on {device:?} in {:?}, {}", model.id(), started.elapsed(), run.provenance.runtime_version);
        assert_eq!(run.response.outputs.len(), request.stems.len());
        for out in &run.response.outputs {
            let bytes = fs::read(job.join(&out.file)).unwrap();
            let samples = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            let (mut sum, mut finite) = (0.0_f64, true);
            for s in samples {
                finite &= s.is_finite();
                sum += f64::from(s) * f64::from(s);
            }
            assert!(finite, "{:?} has a non-finite sample", out.stem);
            println!("  {:?}: rms {:.5}", out.stem, (sum / (bytes.len() / 4) as f64).sqrt());
        }
    }
}
