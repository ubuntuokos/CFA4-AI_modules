//! The worker process: the host starts it next to the supervised ComfyUI and passes, in the
//! environment, the socket path, the port and token of ComfyUI, and its directories.

use std::io::{BufReader, BufWriter};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::ExitCode;

use cfa4_ai_protocol::SOCKET_ENV;
use cfa4_comfy_adapter::comfy::Comfy;
use cfa4_comfy_adapter::{Dirs, serve};

fn main() -> ExitCode {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let port = std::env::var("CFA4_COMFY_PORT").ok().and_then(|p| p.parse::<u16>().ok());
    let token = std::env::var("CFA4_COMFY_TOKEN").ok().filter(|t| !t.is_empty());
    let (Some(socket), Some(port), Some(token), Some(input), Some(output)) = (var(SOCKET_ENV), port, token, var("CFA4_COMFY_INPUT"), var("CFA4_COMFY_OUTPUT"))
    else {
        eprintln!("cfa4-comfy-adapter: the environment is incomplete; the CFA4 host starts this program");
        return ExitCode::from(2);
    };
    let connected = UnixStream::connect(&socket).and_then(|s| Ok((BufReader::new(s.try_clone()?), BufWriter::new(s))));
    let (reader, writer) = match connected {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cfa4-comfy-adapter: cannot connect to {}: {e}", socket.display());
            return ExitCode::from(2);
        }
    };
    let dirs = Dirs { input, output, shm: PathBuf::from("/dev/shm") };
    match std::panic::catch_unwind(|| serve(reader, writer, Comfy::new(port, &token), dirs)) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(e)) => {
            eprintln!("cfa4-comfy-adapter: {e}");
            ExitCode::from(1)
        }
        Err(_) => {
            eprintln!("cfa4-comfy-adapter: internal error");
            ExitCode::from(70)
        }
    }
}
