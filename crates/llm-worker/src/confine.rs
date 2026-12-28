//! The engine launcher (CFA4-DEV-OPENSET-LLM-002 4.2): the worker starts itself with
//! [`CONFINE_ARG`], this single-threaded process locks itself down with the `LlmEngine` sandbox
//! profile and then replaces itself with `llama-server`, which inherits the rules. The engine can
//! read one model file and its own directory, write only its private socket directory, has no
//! IPv4/IPv6 network and may start no other program. With `--gpu` (a CUDA device) it also gets the
//! GPU device nodes (`/dev/dri`, `/dev/nvidia*`); without it the engine gets no GPU access. Strict:
//! without the protections it does not start.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use cfa4_sandbox::{Context, Mode, ProcessKind, Profile};

/// First argument that turns the worker into the engine launcher.
pub const CONFINE_ARG: &str = "--confine-engine";
/// Exit status when the engine could not be confined or started (`EX_CONFIG`).
const EXIT_REFUSED: u8 = 78;

/// What the engine may touch. The launcher gets it as
/// `<model> <socket dir> <binary> <--gpu|--cpu> -- args…`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnginePaths {
    pub model: PathBuf,
    pub socket_dir: PathBuf,
    pub binary: PathBuf,
    /// `true` for a CUDA device: the profile then allows the GPU device nodes.
    pub gpu: bool,
}

/// The sandbox profile of the engine; GPU device nodes only when `paths.gpu` is set.
#[must_use]
pub fn profile(paths: &EnginePaths) -> Profile {
    let context = Context {
        app_dirs: paths.binary.parent().map(PathBuf::from).into_iter().collect(),
        model_source: Some(paths.model.clone()),
        runtime_dir: Some(paths.socket_dir.clone()),
        helper_exes: vec![paths.binary.clone()],
        gpu: paths.gpu,
        ..Context::default()
    };
    Profile::for_process(ProcessKind::LlmEngine, &context)
}

/// The launcher's arguments for `paths` (without the engine's own arguments).
#[must_use]
pub fn launcher_args(paths: &EnginePaths) -> [OsString; 6] {
    [
        CONFINE_ARG.into(),
        paths.model.clone().into(),
        paths.socket_dir.clone().into(),
        paths.binary.clone().into(),
        if paths.gpu { "--gpu" } else { "--cpu" }.into(),
        "--".into(),
    ]
}

/// Runs the launcher with the arguments after [`CONFINE_ARG`]. Returns only on failure: success
/// replaces this process with the engine. The environment is the one the worker prepared.
#[must_use]
pub fn run(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let (Some(model), Some(socket_dir), Some(binary), Some(mode), Some(separator)) = (args.next(), args.next(), args.next(), args.next(), args.next()) else {
        eprintln!("cfa4-llm-worker: {CONFINE_ARG} needs <model> <socket dir> <engine> <--gpu|--cpu> -- arguments");
        return ExitCode::from(EXIT_REFUSED);
    };
    let gpu = match mode.to_str() {
        Some("--gpu") => true,
        Some("--cpu") => false,
        _ => {
            eprintln!("cfa4-llm-worker: {CONFINE_ARG} needs `--gpu` or `--cpu` before `--`");
            return ExitCode::from(EXIT_REFUSED);
        }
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
