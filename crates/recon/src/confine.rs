//! The engine launcher: the worker starts itself with [`CONFINE_ARG`], this single-threaded process
//! locks itself down and then replaces itself with the engine, which inherits the rules. The engine
//! reads the prepared dataset, writes only its own folder, sees only the named graphics cards, has
//! no network and starts no other program. Without the protections it does not start.

use cfa4_sandbox::{Context, Mode, ProcessKind, Profile};
use rustix::process::{Signal, set_parent_process_death_signal};
use std::ffi::OsString;
use std::os::unix::process::{CommandExt, parent_id};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

/// First argument that turns the worker into the launcher.
pub const CONFINE_ARG: &str = "--confine-engine";
/// Exit status when the engine could not be confined or started (`EX_CONFIG`).
pub const EXIT_REFUSED: u8 = 78;

/// What the engine may touch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    pub dataset: PathBuf,
    pub folder: PathBuf,
    pub program: PathBuf,
    pub gpu_devices: Vec<PathBuf>,
}

impl Access {
    pub fn profile(&self) -> Profile {
        let context = Context {
            model_source: Some(self.dataset.clone()),
            runtime_dir: Some(self.folder.clone()),
            helper_exes: vec![self.program.clone()],
            gpu_devices: self.gpu_devices.clone(),
            ..Context::default()
        };
        Profile::for_process(ProcessKind::ReconEngine, &context)
    }

    /// The launcher's arguments: `<worker pid> <dataset> <folder> <program> <cards…> --`.
    pub fn launcher_args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec![CONFINE_ARG.into(), std::process::id().to_string().into()];
        args.extend([&self.dataset, &self.folder, &self.program].into_iter().chain(&self.gpu_devices).map(OsString::from));
        args.push("--".into());
        args
    }
}

/// Runs the launcher with the arguments after [`CONFINE_ARG`]. Returns only on failure.
pub fn run(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let refuse = |why: String| {
        eprintln!("cfa4-recon-worker: {why}");
        ExitCode::from(EXIT_REFUSED)
    };
    let (Some(parent), Some(dataset), Some(folder), Some(program)) = (args.next(), args.next(), args.next(), args.next()) else {
        return refuse(format!("{CONFINE_ARG} needs <worker pid> <dataset> <folder> <engine> [cards] -- arguments"));
    };
    let mut gpu_devices = Vec::new();
    loop {
        match args.next() {
            Some(a) if a == "--" => break,
            Some(a) => gpu_devices.push(PathBuf::from(a)),
            None => return refuse(format!("{CONFINE_ARG} needs `--` before the engine arguments")),
        }
    }
    // The supervisor kills only the worker; the kernel then ends the engine too. A worker that died
    // before this line is found by the changed parent.
    if let Err(e) = set_parent_process_death_signal(Some(Signal::KILL)) {
        return refuse(format!("the engine could not be tied to its worker: {e}"));
    }
    if parent.to_str().and_then(|p| p.parse().ok()) != Some(parent_id()) {
        return refuse("the worker is gone".into());
    }
    let access = Access { dataset: dataset.into(), folder: folder.into(), program: program.into(), gpu_devices };
    if let Err(e) = cfa4_sandbox::apply(&access.profile(), Mode::Strict) {
        return refuse(format!("the engine cannot be confined: {e}"));
    }
    let error = Command::new(&access.program).args(args).exec();
    refuse(format!("cannot start the engine: {error}"))
}
