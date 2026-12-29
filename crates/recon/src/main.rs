//! The `cfa4-recon-worker` process: the worker protocol on stdin/stdout, or the engine launcher.

use cfa4_recon::{adapter, confine, worker};
use std::io::{self, BufReader};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == confine::CONFINE_ARG) {
        return confine::run(args);
    }
    let Ok(launcher) = std::env::current_exe() else { return ExitCode::from(2) };
    let host = worker::Host { launcher, engines: adapter::ENGINES };
    ExitCode::from(worker::serve(BufReader::new(io::stdin()), &mut io::stdout().lock(), &host))
}
