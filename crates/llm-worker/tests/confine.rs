//! The real launcher and the real kernel rules: `/usr/bin/cat` stands in for the engine.

use std::path::Path;
use std::process::{Command, Output};

use cfa4_llm_worker::confine::{EnginePaths, launcher_args, profile};

const WORKER: &str = env!("CARGO_BIN_EXE_cfa4-llm-worker");

fn run(paths: &EnginePaths, argument: &Path) -> Output {
    Command::new(WORKER).args(launcher_args(paths)).arg(argument).output().unwrap()
}

/// Whether this kernel can run the profile at all (containers and old kernels may not).
fn supported(paths: &EnginePaths) -> bool {
    let missing = cfa4_sandbox::missing(&profile(paths), &cfa4_sandbox::probe());
    if !missing.is_empty() {
        eprintln!("SKIPPED: this kernel lacks {}", missing.join(", "));
    }
    missing.is_empty()
}

#[test]
fn the_engine_reads_its_model_and_nothing_else_of_the_user() {
    let tmp = tempfile::tempdir().unwrap();
    let socket_dir = tmp.path().join("sock");
    std::fs::create_dir(&socket_dir).unwrap();
    let model = tmp.path().join("model.gguf");
    std::fs::write(&model, "the model").unwrap();
    let secret = tmp.path().join("secret");
    std::fs::write(&secret, "private").unwrap();
    let paths = EnginePaths { model: model.clone(), socket_dir, binary: std::fs::canonicalize("/usr/bin/cat").unwrap(), gpu: false };
    let ok = run(&paths, &model);
    if !supported(&paths) {
        // strict: nothing starts without the protections
        assert!(!ok.status.success() && ok.stdout.is_empty());
        return;
    }
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    assert_eq!(ok.stdout, b"the model");
    let refused = run(&paths, &secret);
    assert!(!refused.status.success() && refused.stdout.is_empty(), "the secret was read");
}

#[test]
fn wrong_launcher_arguments_start_nothing() {
    let out = Command::new(WORKER).args(["--confine-engine", "only-one"]).output().unwrap();
    assert_eq!(out.status.code(), Some(78));
}

#[test]
fn only_the_gpu_engine_gets_the_gpu_device_nodes() {
    let mut paths = EnginePaths { model: "/m.gguf".into(), socket_dir: "/s".into(), binary: "/e/llama-server".into(), gpu: false };
    assert!(!profile(&paths).gpu);
    assert_eq!(launcher_args(&paths)[0], "--confine-engine");
    paths.gpu = true;
    assert!(profile(&paths).gpu);
    assert_eq!(launcher_args(&paths)[0], "--confine-engine-gpu");
}
