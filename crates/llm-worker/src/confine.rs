//! The engine launcher (CFA4-DEV-OPENSET-LLM-002 4.2): the worker starts itself with
//! [`CONFINE_ARG`], this single-threaded process locks itself down with the `LlmEngine` sandbox
//! profile and then replaces itself with `llama-server`, which inherits the rules. The engine can
//! read one model file and its own directory, write only its private socket directory, has no
//! IPv4/IPv6 network and may start no other program. Strict: without the protections it does not
//! start.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use cfa4_sandbox::{Context, Mode, ProcessKind, Profile};

/// First argument that turns the worker into the engine launcher.
pub const CONFINE_ARG: &str = "--confine-engine";
/// The same for the GPU engine: its sandbox also gets the GPU device nodes.
pub const CONFINE_GPU_ARG: &str = "--confine-engine-gpu";
/// Exit status when the engine could not be confined or started (`EX_CONFIG`).
const EXIT_REFUSED: u8 = 78;

/// What the engine may touch. The launcher gets it as `<model> <socket dir> <binary> -- args…`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnginePaths {
    pub model: PathBuf,
    pub socket_dir: PathBuf,
    pub binary: PathBuf,
    pub gpu: bool,
}

/// The sandbox profile of the engine. Only the GPU engine gets the GPU device nodes.
#[must_use]
pub fn profile(paths: &EnginePaths) -> Profile {
    let context = Context {
        app_dirs: paths.binary.parent().map(PathBuf::from).into_iter().collect(),
        model_source: Some(paths.model.clone()),
        runtime_dir: Some(paths.socket_dir.clone()),
        helper_exes: vec![paths.binary.clone()],
        ..Context::default()
    };
    let mut profile = Profile::for_process(ProcessKind::LlmEngine, &context);
    profile.gpu = paths.gpu;
    profile
}

/// The launcher's arguments for `paths` (without the engine's own arguments).
#[must_use]
pub fn launcher_args(paths: &EnginePaths) -> [OsString; 5] {
    let first = if paths.gpu { CONFINE_GPU_ARG } else { CONFINE_ARG };
    [first.into(), paths.model.clone().into(), paths.socket_dir.clone().into(), paths.binary.clone().into(), "--".into()]
}

/// Runs the launcher with the arguments after [`CONFINE_ARG`]. Returns only on failure: success
/// replaces this process with the engine. The environment is the one the worker prepared.
#[must_use]
pub fn run(gpu: bool, mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let (Some(model), Some(socket_dir), Some(binary), Some(separator)) = (args.next(), args.next(), args.next(), args.next()) else {
        eprintln!("cfa4-llm-worker: {CONFINE_ARG} needs <model> <socket dir> <engine> -- arguments");
        return ExitCode::from(EXIT_REFUSED);
    };
    if separator != "--" {
        eprintln!("cfa4-llm-worker: {CONFINE_ARG} needs `--` before the engine arguments");
        return ExitCode::from(EXIT_REFUSED);
    }
    let paths = EnginePaths { model: model.into(), socket_dir: socket_dir.into(), binary: binary.into(), gpu };
    if let Err(e) = cfa4_sandbox::apply(&profile(&paths), Mode::Strict) {
        eprintln!("cfa4-llm-worker: the engine cannot be confined: {e}");
        return ExitCode::from(EXIT_REFUSED);
    }
    let error = Command::new(&paths.binary).args(args).exec();
    eprintln!("cfa4-llm-worker: cannot start the engine: {error}");
    ExitCode::from(EXIT_REFUSED)
}
