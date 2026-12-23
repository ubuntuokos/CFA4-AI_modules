//! The worker process: the host starts it and passes the socket path in `CFA4_AI_SOCKET`.

use std::io::{BufReader, BufWriter};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::ExitCode;

use cfa4_ai_protocol::SOCKET_ENV;
#[cfg(not(feature = "ort"))]
use cfa4_piper_worker::EngineError;
use cfa4_piper_worker::{SHM_DIR, serve};

#[cfg(not(feature = "ort"))]
fn load(_: &std::path::Path, _: &str) -> Result<Box<dyn cfa4_piper_worker::Engine>, EngineError> {
    Err(EngineError { code: cfa4_ai_protocol::ErrorCode::Unsupported, message: "built without the `ort` feature".into() })
}

#[cfg(feature = "ort")]
use cfa4_piper_worker::engine::load;

fn main() -> ExitCode {
    let Some(path) = std::env::var_os(SOCKET_ENV).map(PathBuf::from) else {
        eprintln!("cfa4-piper-worker: {SOCKET_ENV} is not set; the CFA4 host starts this program");
        return ExitCode::from(2);
    };
    let stream = match UnixStream::connect(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cfa4-piper-worker: cannot connect to {}: {e}", path.display());
            return ExitCode::from(2);
        }
    };
    let reader = match stream.try_clone() {
        Ok(r) => BufReader::new(r),
        Err(e) => {
            eprintln!("cfa4-piper-worker: {e}");
            return ExitCode::from(2);
        }
    };
    let result = std::panic::catch_unwind(|| serve(reader, BufWriter::new(stream), &load, std::path::Path::new(SHM_DIR)));
    match result {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(e)) => {
            eprintln!("cfa4-piper-worker: {e}");
            ExitCode::from(1)
        }
        Err(_) => {
            eprintln!("cfa4-piper-worker: internal error");
            ExitCode::from(70)
        }
    }
}
