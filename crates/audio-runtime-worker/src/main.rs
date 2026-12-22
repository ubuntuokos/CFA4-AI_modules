//! The `cfa4-audio-runtime-worker` process: JSON lines on stdin/stdout, nothing else.

use std::io::{self, BufReader};
use std::path::PathBuf;

fn main() {
    let mut backend = "mock".to_string();
    let mut shm_dir = PathBuf::from(cfa4_audiocpp_adapter::SHM_DIR);
    let mut lib: Option<PathBuf> = None;
    let mut allow_crash = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--backend" => {
                if let Some(v) = args.next() {
                    backend = v;
                }
            }
            "--shm-dir" => {
                if let Some(v) = args.next() {
                    shm_dir = PathBuf::from(v);
                }
            }
            "--lib" => {
                if let Some(v) = args.next() {
                    lib = Some(PathBuf::from(v));
                }
            }
            "--allow-crash-test" => allow_crash = true,
            _ => {}
        }
    }
    let mut out = io::stdout().lock();
    let code = cfa4_audio_runtime_worker::serve(BufReader::new(io::stdin()), &mut out, &backend, &shm_dir, lib.as_deref(), allow_crash);
    std::process::exit(code);
}
