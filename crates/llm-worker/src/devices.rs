//! The GPUs the Vulkan engine sees (CFA4-DEV-OPENSET-LLM-002 H14), so the user can choose one.
//! Only the engine's own `--list-devices` is run: no model is read and nothing is loaded.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use cfa4_ai_protocol::MAX_GPU_INDEX;
use cfa4_ai_runtime_api::{BackendKind, DeviceDescriptor};

/// Longest list read from the engine.
const MAX_BYTES: u64 = 64 * 1024;
/// A driver that hangs must not hang the caller.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The GPUs of `engine`, numbered as the worker numbers them (`gpu<N>` is the engine's `Vulkan<N>`).
/// Empty when there is no such engine, it fails or it does not answer in time.
#[must_use]
pub fn list_gpus(engine: &Path) -> Vec<DeviceDescriptor> {
    list_within(engine, TIMEOUT)
}

fn list_within(engine: &Path, timeout: Duration) -> Vec<DeviceDescriptor> {
    let mut cmd = Command::new(engine);
    cmd.arg("--list-devices").env_clear().env("CUDA_VISIBLE_DEVICES", "");
    if let Some(v) = std::env::var_os("LD_LIBRARY_PATH") {
        cmd.env("LD_LIBRARY_PATH", v);
    }
    let Ok(mut child) = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        return Vec::new();
    };
    let out = child.stdout.take();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut text = Vec::new();
        if let Some(out) = out {
            // a read error keeps what arrived before it
            let _ = out.take(MAX_BYTES).read_to_end(&mut text);
        }
        let _ = tx.send(text);
    });
    let text = rx.recv_timeout(timeout);
    // the list is complete or overdue either way: the child has nothing more to tell
    let _ = child.kill();
    let _ = child.wait();
    text.map(|t| parse(&String::from_utf8_lossy(&t))).unwrap_or_default()
}

/// Lines like `  Vulkan0: NVIDIA RTX A4000 (16376 MiB, 15000 MiB free)`.
fn parse(text: &str) -> Vec<DeviceDescriptor> {
    text.lines().filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<DeviceDescriptor> {
    let (id, rest) = line.trim().split_once(':')?;
    let index = id.strip_prefix("Vulkan")?.parse::<u8>().ok().filter(|n| *n <= MAX_GPU_INDEX)?;
    let rest = rest.trim();
    let (name, memory) = rest.rsplit_once(" (").map_or((rest, ""), |(n, m)| (n, m));
    // a software rasteriser is not a graphics card
    if name.is_empty() || name.contains("llvmpipe") {
        return None;
    }
    let mut sizes = memory.split(',').map(|part| {
        let mib = part.trim().split_once(" MiB")?.0.parse::<u64>().ok()?;
        mib.checked_mul(1024 * 1024)
    });
    Some(DeviceDescriptor {
        id: format!("gpu{index}"),
        backend: BackendKind::Vulkan,
        name: name.to_owned(),
        vendor: None,
        total_memory_bytes: sizes.next().flatten(),
        available_memory_bytes: sizes.next().flatten(),
        is_available: true,
        capability_tags: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn script(dir: &Path, body: &str) -> std::path::PathBuf {
        let path = dir.join("engine");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    #[test]
    fn cards_are_read_and_other_lines_are_not() {
        let found = parse(
            "Available devices:\n  Vulkan0: NVIDIA RTX A4000 (16376 MiB, 15000 MiB free)\n  Vulkan1: llvmpipe (LLVM 20) (1 MiB, 1 MiB free)\n  Vulkan2: Intel(R) Arc(tm) (DG2)\n  Vulkan200: x\n  CUDA0: y\n",
        );
        assert_eq!(found.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["gpu0", "gpu2"]);
        assert_eq!(found[0].name, "NVIDIA RTX A4000");
        assert_eq!(found[0].total_memory_bytes, Some(16376 * 1024 * 1024));
        assert_eq!(found[0].available_memory_bytes, Some(15000 * 1024 * 1024));
        assert_eq!(found[1].total_memory_bytes, None);
    }

    #[test]
    fn a_missing_or_hanging_engine_gives_no_card() {
        let dir = tempfile::tempdir().unwrap();
        assert!(list_gpus(&dir.path().join("none")).is_empty());
        let hangs = script(dir.path(), "exec sleep 30");
        assert!(list_within(&hangs, Duration::from_millis(200)).is_empty());
        let answers = script(dir.path(), "echo '  Vulkan0: AMD Radeon (8192 MiB, 8000 MiB free)'");
        assert_eq!(list_gpus(&answers).len(), 1);
    }
}
