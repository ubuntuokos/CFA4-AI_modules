//! `cfa4-skillscan-launch [--read PATH]... [--exec PATH]... --work DIR -- PROGRAM ARGS...`
//!
//! Confines itself (the skill scanner profile, strict) and then replaces itself with the scanner
//! (CFA4-SKILLS-PLAN-001 S3-2). The scanner reads only the `--read` paths (the skill folder under
//! review and its own program files) and the system libraries, writes only inside its private
//! `--work` folder, opens no network socket and starts only the `--exec` programs. If the
//! confinement is not possible, nothing starts: the error is printed as `{"ok": false, "error": ...}`
//! and the exit code is 2. The environment is passed on as given (the caller cleans it).

use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use cfa4_sandbox::{Context, Mode, ProcessKind, Profile, apply};

fn fail(msg: &str) -> ExitCode {
    println!("{}", serde_json::json!({ "ok": false, "error": msg }));
    ExitCode::from(2)
}

const USAGE: &str = "usage: cfa4-skillscan-launch [--read PATH]... [--exec PATH]... --work DIR -- PROGRAM ARGS...";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let mut read = Vec::new();
    let mut exec = Vec::new();
    let mut work = None;
    loop {
        match args.next() {
            Some(a) if a == "--read" => match args.next() {
                Some(p) => read.push(PathBuf::from(p)),
                None => return fail("--read needs a path"),
            },
            Some(a) if a == "--exec" => match args.next() {
                Some(p) => exec.push(PathBuf::from(p)),
                None => return fail("--exec needs a path"),
            },
            Some(a) if a == "--work" => match args.next() {
                Some(p) => work = Some(PathBuf::from(p)),
                None => return fail("--work needs a folder"),
            },
            Some(a) if a == "--" => break,
            _ => return fail(USAGE),
        }
    }
    let Some(program) = args.next() else { return fail("no program given") };
    let program = PathBuf::from(program);
    let Some(work) = work else { return fail("no --work folder given") };
    let Ok(real) = program.canonicalize() else { return fail("the program does not exist") };

    let mut profile = Profile::for_process(ProcessKind::SkillScanner, &Context::default());
    profile.read = read;
    profile.read.push(program.clone());
    profile.read.push(real.clone());
    profile.write.push(work);
    profile.exec = exec;
    profile.exec.push(program.clone());
    profile.exec.push(real);
    if let Err(e) = apply(&profile, Mode::Strict) {
        return fail(&format!("cannot confine the skill scanner: {e}"));
    }
    let err = Command::new(&program).args(args).exec();
    fail(&format!("cannot start the skill scanner: {err}"))
}
