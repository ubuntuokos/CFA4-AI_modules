//! The worker process: the host starts it and passes the socket path in `CFA4_AI_SOCKET`.
//!
//! Settings come from the environment the host sets (nothing is searched or guessed):
//! `CFA4_LLAMA_SERVER` (absolute path of the engine binary, required to load a model),
//! `CFA4_LLAMA_SERVER_VULKAN` (the engine built with Vulkan, optional; used when the host asks for a GPU,
//! without it a GPU load starts `CFA4_LLAMA_SERVER` for CUDA),
//! `GGML_VK_VISIBLE_DEVICES` (the cards the host allows; its GPU numbers count within this list),
//! `CFA4_LLAMA_SERVER_VULKAN` (the engine built with Vulkan, optional; used when the host asks for a GPU),
//! `GGML_VK_VISIBLE_DEVICES` (the cards the host allows; its GPU numbers count within this list),
//! `CFA4_LLM_THREADS` (CPU threads from the host's reservation, default 4),
//! `CFA4_LLM_CONTEXT` (tokens, default 8192), `CFA4_LLM_LOAD_TIMEOUT_S` (default 600) and
//! `XDG_RUNTIME_DIR` (where the engine's private socket directory goes).

use std::io::{BufReader, BufWriter};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use cfa4_ai_protocol::SOCKET_ENV;
use cfa4_llm_worker::{LlamaServerBackend, LlamaServerConfig, SHM_DIR, confine, cpu_path, serve};

fn env_number(name: &str, default: u32, range: std::ops::RangeInclusive<u32>) -> u32 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).filter(|n| range.contains(n)).unwrap_or(default)
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_ref().is_some_and(|a| a == confine::CONFINE_ARG || a == confine::CONFINE_GPU_ARG) {
        return confine::run(first.is_some_and(|a| a == confine::CONFINE_GPU_ARG), args);
    }
    let launcher = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cfa4-llm-worker: cannot find its own program, so the engine cannot be confined: {e}");
            return ExitCode::from(2);
        }
    };
    let Some(path) = std::env::var_os(SOCKET_ENV).map(PathBuf::from) else {
        eprintln!("cfa4-llm-worker: {SOCKET_ENV} is not set; the CFA4 host starts this program");
        return ExitCode::from(2);
    };
    let stream = match UnixStream::connect(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cfa4-llm-worker: cannot connect to {}: {e}", path.display());
            return ExitCode::from(2);
        }
    };
    let reader = match stream.try_clone() {
        Ok(r) => BufReader::new(r),
        Err(e) => {
            eprintln!("cfa4-llm-worker: {e}");
            return ExitCode::from(2);
        }
    };
    let config = LlamaServerConfig {
        binary: std::env::var_os("CFA4_LLAMA_SERVER").map(PathBuf::from).unwrap_or_default(),
        launcher: Some(launcher),
        gpu_binary: std::env::var_os("CFA4_LLAMA_SERVER_VULKAN").map(PathBuf::from),
        vulkan_visible: std::env::var("GGML_VK_VISIBLE_DEVICES").ok(),
        gpu_binary: std::env::var_os("CFA4_LLAMA_SERVER_VULKAN").map(PathBuf::from),
        vulkan_visible: std::env::var("GGML_VK_VISIBLE_DEVICES").ok(),
        runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from),
        threads: env_number("CFA4_LLM_THREADS", 4, 1..=512),
        context: env_number("CFA4_LLM_CONTEXT", 8192, 256..=1 << 20),
        load_timeout: Duration::from_secs(u64::from(env_number("CFA4_LLM_LOAD_TIMEOUT_S", 600, 1..=86_400))),
    };
    eprintln!("cfa4-llm-worker: processor path {}", cpu_path().unwrap_or("none (no AVX2)"));
    let backend = Box::new(LlamaServerBackend::new(config));
    let result = std::panic::catch_unwind(|| serve(reader, BufWriter::new(stream), backend, std::path::Path::new(SHM_DIR)));
    match result {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(e)) => {
            eprintln!("cfa4-llm-worker: {e}");
            ExitCode::from(1)
        }
        Err(_) => {
            eprintln!("cfa4-llm-worker: internal error");
            ExitCode::from(70)
        }
    }
}
