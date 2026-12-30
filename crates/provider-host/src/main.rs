//! `cfa4-provider-host --dir <private 0700 directory> --config <JSON>`: started by the engine.
//! It confines itself before it starts a thread or reads anything from a server, and it ends when
//! the engine does.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::os::unix::process::parent_id;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use cfa4_provider_host::{HostConfig, SOCKET_NAME, host_profile, serve};
use cfa4_sandbox::Mode;

/// `EX_CONFIG`: refused to run.
const EXIT_REFUSED: u8 = 78;

fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let (mut dir, mut config) = (None, None);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or("every option needs a value")?;
        match flag.to_str() {
            Some("--dir") => dir = Some(PathBuf::from(value)),
            Some("--config") => config = value.into_string().ok(),
            _ => return Err("usage: cfa4-provider-host --dir <dir> --config <json>".into()),
        }
    }
    let dir = dir.ok_or("--dir is required")?;
    let config: HostConfig = serde_json::from_str(&config.ok_or("--config is required")?).map_err(|e| format!("bad configuration: {e}"))?;
    let meta = std::fs::metadata(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !dir.is_absolute() || !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
        return Err("the socket directory must be an absolute directory with mode 0700".into());
    }
    let program_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from));
    cfa4_sandbox::apply(&host_profile(&config, dir.clone(), program_dir), Mode::Strict).map_err(|e| format!("cannot confine the host: {e}"))?;
    let listener = UnixListener::bind(dir.join(SOCKET_NAME)).map_err(|e| format!("cannot open the socket: {e}"))?;
    let parent = parent_id();
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_secs(1));
            if parent_id() != parent {
                std::process::exit(0);
            }
        }
    });
    serve(&listener, config).map_err(|e| format!("the socket failed: {e}"))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cfa4-provider-host: {e}");
            ExitCode::from(EXIT_REFUSED)
        }
    }
}
