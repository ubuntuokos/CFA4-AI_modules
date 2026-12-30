//! `cfa4-convert-launch [--read PATH]... --work DIR -- PYTHON ARGS...`
//!
//! Confines itself (the model converter profile, strict) and then replaces itself with the Python
//! interpreter that converts a pickle model file (CFA4-MODEL-MANAGER-001 15.3/F). The converter
//! reads only the `--read` paths and the system libraries, writes only inside its private `--work`
//! folder (the safetensors library writes a temporary file and renames it), opens no network socket
//! and starts no other program. If the confinement is not possible, nothing starts: the error is
//! printed as `{"ok": false, "error": ...}` and the exit code is 2.

use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use cfa4_sandbox::{Context, Mode, Network, ProcessKind, Profile, apply};

fn fail(msg: &str) -> ExitCode {
    println!("{}", serde_json::json!({ "ok": false, "error": msg }));
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let mut read = Vec::new();
    let mut work = None;
    loop {
        match args.next() {
            Some(a) if a == "--read" => match args.next() {
                Some(p) => read.push(PathBuf::from(p)),
                None => return fail("--read needs a path"),
            },
            Some(a) if a == "--work" => match args.next() {
                Some(p) => work = Some(PathBuf::from(p)),
                None => return fail("--work needs a folder"),
            },
            Some(a) if a == "--" => break,
            _ => return fail("usage: cfa4-convert-launch [--read PATH]... --work DIR -- PYTHON ARGS..."),
        }
    }
    let Some(python) = args.next() else { return fail("no interpreter given") };
    let python = PathBuf::from(python);
    let Some(work) = work else { return fail("no --work folder given") };
    let Ok(real) = python.canonicalize() else { return fail("the interpreter does not exist") };

    let mut profile = Profile::for_process(ProcessKind::ModelConverter, &Context::default());
    profile.read = read;
    profile.read.push(python.clone());
    profile.read.push(real.clone());
    profile.write.push(work.clone());
    profile.exec = vec![python.clone(), real];
    profile.network = Network::None;
    if let Err(e) = apply(&profile, Mode::Strict) {
        return fail(&format!("cannot confine the model converter: {e}"));
    }
    let err = Command::new(&python).args(args).env_clear().env("HOME", "/nonexistent").env("PATH", "/usr/bin:/bin").env("TMPDIR", &work).exec();
    fail(&format!("cannot start the model converter: {err}"))
}
