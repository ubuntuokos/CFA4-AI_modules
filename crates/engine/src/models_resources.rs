//! `models.resources`: what this machine offers a model (CFA4-NVIDIA-BUILD-MODEL-MANAGER-001 plan 1.7,
//! 6h, E5b). It reads, it never writes: the existing hardware discovery of `cfa4-tasks`
//! (`CompositeHardwareProvider`: `/proc`, `/sys`, the DRM nodes) and the free space of the model stores
//! the user chose. What was *measured* on the host and what is only *derived* for `models.fit` are
//! kept in separate fields; a value that cannot be found is `null`, never a guess. No network, no
//! model load, no GPU memory of a running model (that belongs to the runtime supervisor).

use std::future::Future;
use std::path::Path;
use std::task::{Context, Poll, Waker};

use cfa4_ai_models::location;
use cfa4_ai_runtime_api::{DeviceKind, DeviceProfile, HardwareProvider};
use cfa4_tasks::CompositeHardwareProvider;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always};
use crate::{Result, Session};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// The discovered devices, or why there are none. The providers only read files, so the future
/// finishes on its first poll; one that does not is reported as an error instead of waited for.
pub(crate) fn probe_now() -> (Vec<DeviceProfile>, bool, Vec<String>) {
    let provider = CompositeHardwareProvider::new();
    let mut fut = std::pin::pin!(provider.probe());
    let mut cx = Context::from_waker(Waker::noop());
    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(Ok(r)) => (r.devices, r.partial, r.errors.iter().map(|e| format!("{e:?}")).collect()),
        Poll::Ready(Err(e)) => (Vec::new(), true, vec![format!("{e:?}")]),
        Poll::Pending => (Vec::new(), true, vec!["the hardware probe did not finish".to_owned()]),
    }
}

/// The input `models.fit` takes, derived from what was measured: the total RAM, the logical
/// threads and the largest dedicated VRAM. Each is `None` when it could not be found.
pub(crate) struct Derived {
    pub ram_gb: Option<f64>,
    pub cpu_cores: Option<usize>,
    pub vram_gb: Option<f64>,
}

pub(crate) fn derive(devices: &[DeviceProfile]) -> Derived {
    let cpu = devices.iter().find(|d| d.kind == DeviceKind::Cpu);
    let ram_gb = cpu.and_then(|d| d.memory.total_ram_bytes).map(|b| b as f64 / GIB).filter(|v| *v > 0.0);
    let cpu_cores =
        cpu.and_then(|d| d.cpu.as_ref()).and_then(|c| c.logical_threads.or(c.physical_cores)).and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0);
    let vram_gb = devices
        .iter()
        .filter(|d| d.kind == DeviceKind::Gpu)
        .filter_map(|d| d.memory.dedicated_vram_total_bytes)
        .max()
        .map(|b| b as f64 / GIB)
        .filter(|v| *v > 0.0);
    Derived { ram_gb, cpu_cores, vram_gb }
}

fn device_json(d: &DeviceProfile) -> Value {
    json!({
        "id": d.id,
        "kind": format!("{:?}", d.kind),
        "vendor": format!("{:?}", d.vendor),
        "model": d.model,
        "available": d.is_available,
        "totalRamBytes": d.memory.total_ram_bytes,
        "availableRamBytes": d.memory.available_ram_bytes,
        "dedicatedVramTotalBytes": d.memory.dedicated_vram_total_bytes,
        "dedicatedVramAvailableBytes": d.memory.dedicated_vram_available_bytes,
        "sharedMemoryTotalBytes": d.memory.shared_system_memory_total_bytes,
        "logicalThreads": d.cpu.as_ref().and_then(|c| c.logical_threads),
        "physicalCores": d.cpu.as_ref().and_then(|c| c.physical_cores),
    })
}

fn resources(s: &mut Session, _: &Value) -> Result<Value> {
    let (devices, partial, errors) = probe_now();
    let d = derive(&devices);
    let stores: Vec<Value> = s
        .prefs
        .model_stores
        .iter()
        .enumerate()
        .map(|(i, root)| {
            let p = Path::new(root);
            let available = p.is_dir();
            json!({"index": i, "root": root, "available": available, "freeBytes": if available { location::free_space(p).ok() } else { None }})
        })
        .collect();
    Ok(json!({
        // read from the host (null = not found)
        "measured": {"devices": devices.iter().map(device_json).collect::<Vec<_>>(), "stores": stores},
        // not measured: the numbers `models.fit` takes, derived from the measurement above
        "derived": {"fit": {"ramGb": d.ram_gb, "cpuCores": d.cpu_cores, "vramGb": d.vram_gb}},
        "partial": partial,
        "errors": errors,
    }))
}

pub fn commands() -> Vec<CommandSpec> {
    let q = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal: false };
    vec![q("models.resources", "Machine Resources for Models", "{}", resources)]
}
