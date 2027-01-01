//! AHTO hardware discovery providers (CFA4-AMPERITE-INTEGRATION-001 FINAL 3.3, §2.2, §6, §14.7, F1).
//!
//! Providers turn the machine's hardware into the normalized [`DeviceProfile`] of
//! `cfa4-ai-runtime-api`:
//!
//! - [`CpuHardwareProvider`] reads `/proc` and `/sys` for the CPU and system RAM.
//! - [`SysfsGpuHardwareProvider`] builds on the existing ACS-3 sysfs reading (`gpumem`)
//!   and covers every DRM node (AMD, Intel, NVIDIA), with dedicated VRAM and shared
//!   system memory kept apart.
//! - [`NvmlGpuHardwareProvider`] normalizes the NVIDIA primary adapter data from
//!   NVML. The FFI probe lives in `cfa4-platform::nvml`; it is injected here as a
//!   [`NvmlProbeFn`] so the L2 crate never depends upward on the L5 platform crate.
//! - [`RocmGpuHardwareProvider`] is the AMD adapter skeleton: KFD topology sysfs and
//!   the installed ROCm/amdgpu version. Without AMD hardware it stays at
//!   `DISCOVERED`/`BUILD_VALIDATED` (D10).
//! - [`IntelGpuHardwareProvider`] is the Intel adapter skeleton: DRM/sysfs discovery
//!   with oneAPI/Level Zero/Vulkan capability declarations and shared system memory
//!   kept separate from dedicated VRAM (D10, B8 deferred physical test).
//! - [`NpuHardwareProvider`] reads the `accel` nodes (neural processors); read-only, and a
//!   machine without one reports nothing (CFA4-MODEL-RUNTIME-MANAGER-001 3.0, MR-20).
//! - [`CompositeHardwareProvider`] runs the providers, merges by PCI address and
//!   fills system RAM from the CPU profile.
//!
//! Every filesystem provider takes a `root` so tests can point it at a fake tree; the
//! default constructors use `/`. A missing or hostile value becomes `None`/`Unknown`,
//! never a panic or a fabricated default (plan §2.2).

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use cfa4_ai_runtime_api::{
    BackendKind, CpuProfile, DeviceInventory, DeviceKind, DeviceProfile, DeviceRoleAssignment, DriverAccessMode, GpuArchitecture, HardwareDiscoveryError,
    HardwareDiscoveryState, HardwareProbeResult, HardwareProvider, MemoryModel, NvmlDevice, NvmlProbe, NvmlVirtualizationMode, Vendor,
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;

/// Reads at most this many bytes from one sysfs/proc attribute. `/proc/meminfo`,
/// `/proc/self/limits` and `/proc/self/status` are a few kB; 64 kB covers them.
const MAX_ATTR_BYTES: u64 = 64 * 1024;
/// `/proc/cpuinfo` grows with the core count (one block per thread): read more of it.
const MAX_CPUINFO_BYTES: u64 = 4 * 1024 * 1024;

fn read_text_limit(root: &Path, rel: &str, limit: u64) -> Option<String> {
    use std::io::Read;
    let file = fs::File::open(root.join(rel.trim_start_matches('/'))).ok()?;
    let mut buf = String::new();
    file.take(limit).read_to_string(&mut buf).ok()?;
    Some(buf)
}

fn read_text(root: &Path, rel: &str) -> Option<String> {
    read_text_limit(root, rel, MAX_ATTR_BYTES)
}

fn read_trimmed(root: &Path, rel: &str) -> Option<String> {
    read_text(root, rel).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Instruction sets reported in one line that the CPU profile keeps (plan §2.2).
const KNOWN_INSTRUCTION_SETS: &[&str] = &["sse4_2", "aes", "avx", "fma", "avx2", "avx512f", "avx512bw", "avx512vl", "neon"];

fn meminfo_bytes(root: &Path, key: &str) -> Option<u64> {
    read_text(root, "proc/meminfo")?.lines().find_map(|l| {
        let value = l.strip_prefix(key)?.trim().trim_end_matches("kB").trim();
        value.parse::<u64>().ok().map(|kb| kb.saturating_mul(1024))
    })
}

/// `RLIMIT_MEMLOCK` soft limit from `/proc/self/limits`. `None` when missing or
/// unlimited: the file says `unlimited`, which no byte count can express.
fn memlock_limit_bytes(root: &Path) -> Option<u64> {
    read_text(root, "proc/self/limits")?.lines().find_map(|l| {
        let rest = l.strip_prefix("Max locked memory")?;
        let mut parts = rest.split_whitespace();
        let soft = parts.next()?.replace(',', "");
        let _hard = parts.next()?;
        let unit = parts.next()?;
        let value = soft.parse::<u64>().ok()?;
        match unit {
            "bytes" => Some(value),
            "kilobytes" | "kb" => value.checked_mul(1024),
            "megabytes" | "mb" => value.checked_mul(1024 * 1024),
            "gigabytes" | "gb" => value.checked_mul(1024 * 1024 * 1024),
            _ => None,
        }
    })
}

fn count_numa_nodes(root: &Path) -> Option<u32> {
    let entries = fs::read_dir(root.join("sys/devices/system/node")).ok()?;
    let count = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.strip_prefix("node").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .count();
    (count > 0).then_some(u32::try_from(count).unwrap_or(u32::MAX))
}

/// The fields the CPU profile reads from `/proc/cpuinfo`, parsed in one pass.
#[derive(Debug, Default)]
struct CpuInfo {
    model: Option<String>,
    processors: u32,
    physical_cores: Option<u32>,
    instruction_sets: Vec<String>,
}

fn parse_cpuinfo(text: &str) -> CpuInfo {
    let mut info = CpuInfo::default();
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    let mut physical = None;
    let mut core = None;
    let finish = |physical: &mut Option<u32>, core: &mut Option<u32>, pairs: &mut Vec<(u32, u32)>| {
        if let (Some(p), Some(c)) = (physical.take(), core.take()) {
            pairs.push((p, c));
        }
        *physical = None;
        *core = None;
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            finish(&mut physical, &mut core, &mut pairs);
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "processor" => {
                finish(&mut physical, &mut core, &mut pairs);
                if value.parse::<u32>().is_ok() {
                    info.processors = info.processors.saturating_add(1);
                }
            }
            "model name" if info.model.is_none() && !value.is_empty() => info.model = Some(value.to_string()),
            "physical id" => physical = value.parse().ok(),
            "core id" => core = value.parse().ok(),
            "flags" if info.instruction_sets.is_empty() => {
                let flags: Vec<&str> = value.split_whitespace().collect();
                info.instruction_sets = KNOWN_INSTRUCTION_SETS.iter().filter(|set| flags.contains(set)).map(|set| (*set).to_string()).collect();
            }
            _ => {}
        }
    }
    finish(&mut physical, &mut core, &mut pairs);
    pairs.sort_unstable();
    pairs.dedup();
    info.physical_cores = (!pairs.is_empty()).then_some(u32::try_from(pairs.len()).unwrap_or(u32::MAX));
    info
}

/// CPU hardware provider (plan §2.2 CPU- és rendszerprofil).
#[derive(Debug, Clone)]
pub struct CpuHardwareProvider {
    root: PathBuf,
}

impl Default for CpuHardwareProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuHardwareProvider {
    pub fn new() -> Self {
        Self { root: PathBuf::from("/") }
    }

    pub fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    fn probe_sync(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let cpuinfo = read_text_limit(&self.root, "proc/cpuinfo", MAX_CPUINFO_BYTES).map(|text| parse_cpuinfo(&text)).unwrap_or_default();
        let model = cpuinfo.model.clone().unwrap_or_else(|| "Unknown CPU".to_string());

        let total_ram = meminfo_bytes(&self.root, "MemTotal:");
        let available_ram = meminfo_bytes(&self.root, "MemAvailable:");
        let swap_total = meminfo_bytes(&self.root, "SwapTotal:");
        let swap_free = meminfo_bytes(&self.root, "SwapFree:");

        let numa_node = self.root.join("sys/devices/system/node/node0").is_dir().then_some(0);
        let numa_nodes = count_numa_nodes(&self.root);

        let lower = model.to_lowercase();
        let vendor = if lower.contains("intel") {
            Vendor::Intel
        } else if lower.contains("amd") {
            Vendor::Amd
        } else {
            Vendor::Unknown
        };

        let mut profile = DeviceProfile::empty("cpu:0".to_string(), DeviceKind::Cpu, vendor, model);
        profile.compute.architecture = GpuArchitecture::Other { name: std::env::consts::ARCH.to_string() };
        profile.compute.supported_precisions = vec!["fp32".to_string()];
        profile.memory.memory_model = MemoryModel::SharedSystem;
        profile.memory.total_ram_bytes = total_ram;
        profile.memory.available_ram_bytes = available_ram;
        profile.memory.shared_system_memory_total_bytes = total_ram;
        profile.memory.shared_system_memory_available_bytes = available_ram;
        profile.memory.swap_total_bytes = swap_total;
        profile.memory.swap_free_bytes = swap_free;
        profile.memory.pinned_ram_limit_bytes = memlock_limit_bytes(&self.root);
        profile.topology.numa_node = numa_node;
        profile.topology.display_attached_known = true;
        profile.cpu = Some(CpuProfile {
            physical_cores: cpuinfo.physical_cores,
            logical_threads: (cpuinfo.processors > 0).then_some(cpuinfo.processors),
            instruction_sets: cpuinfo.instruction_sets,
            numa_nodes,
            affinity_cpus: read_text(&self.root, "proc/self/status")
                .and_then(|s| s.lines().find_map(|l| l.strip_prefix("Cpus_allowed_list:").map(|v| v.trim().to_string()))),
        });
        profile.supported_backends = vec![BackendKind::Cpu];
        Ok(HardwareProbeResult { devices: vec![profile], partial: false, errors: Vec::new() })
    }
}

#[async_trait]
impl HardwareProvider for CpuHardwareProvider {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        self.probe_sync()
    }
}

fn vendor_from_id(id: Option<u32>) -> Vendor {
    match id {
        Some(0x10de) => Vendor::Nvidia,
        Some(0x1002) => Vendor::Amd,
        Some(0x8086) => Vendor::Intel,
        _ => Vendor::Unknown,
    }
}

fn backend_names(vendor: Vendor) -> Vec<BackendKind> {
    match vendor {
        Vendor::Nvidia => vec![BackendKind::Cuda, BackendKind::Vulkan],
        Vendor::Amd => vec![BackendKind::Rocm, BackendKind::Vulkan],
        Vendor::Intel => vec![BackendKind::Vulkan, BackendKind::Other { name: "level_zero".into() }, BackendKind::Other { name: "oneapi".into() }],
        Vendor::Unknown => Vec::new(),
    }
}

fn display_gpu_nodes(root: &Path) -> Vec<String> {
    let drm = root.join("sys/class/drm");
    let Ok(entries) = fs::read_dir(&drm) else {
        return Vec::new();
    };
    // Per physical device prefer the render node, but keep a card-only GPU.
    let mut groups: BTreeMap<PathBuf, (Option<String>, Option<String>)> = BTreeMap::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let render = name.strip_prefix("renderD").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let card = !render && name.strip_prefix("card").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if !render && !card {
            continue;
        }
        let device = drm.join(&name).join("device");
        let key = fs::canonicalize(&device).unwrap_or(device);
        let slot = groups.entry(key).or_default();
        if render {
            slot.0.get_or_insert(name);
        } else {
            slot.1.get_or_insert(name);
        }
    }
    let mut nodes: Vec<String> = groups.into_values().filter_map(|(render, card)| render.or(card)).collect();
    nodes.sort();
    nodes
}

fn driver_name(root: &Path, node: &str) -> Option<String> {
    let link = root.join("sys/class/drm").join(node).join("device/driver");
    if let Ok(target) = fs::read_link(&link)
        && let Some(name) = target.file_name().and_then(|n| n.to_str())
    {
        return Some(name.to_string());
    }
    let rel = format!("sys/class/drm/{node}/device/uevent");
    read_text(root, &rel).and_then(|text| text.lines().find_map(|l| l.strip_prefix("DRIVER=").map(|v| v.trim().to_string())))
}

fn driver_access_mode(root: &Path, node: &str, driver: Option<&str>) -> DriverAccessMode {
    let device = root.join("sys/class/drm").join(node).join("device");
    // An SR-IOV virtual function has a `physfn` link; a VF or a vfio-bound
    // device is reached through a virtual driver path (D4).
    if device.join("physfn").exists() || matches!(driver, Some("vfio-pci" | "virtio-pci")) {
        return DriverAccessMode::Virtual;
    }
    let canonical = fs::canonicalize(&device).unwrap_or(device);
    if canonical.components().any(|c| c.as_os_str().to_string_lossy().contains("virtfn")) {
        return DriverAccessMode::Virtual;
    }
    match driver {
        Some(_) => DriverAccessMode::Native,
        None => DriverAccessMode::Unknown,
    }
}

fn model_from_uevent(root: &Path, node: &str, vendor: Vendor) -> String {
    read_text(root, &format!("sys/class/drm/{node}/device/uevent"))
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("PCI_ID=").map(|r| r.trim().to_string())))
        .unwrap_or_else(|| format!("{vendor:?} GPU"))
}

/// Scans DRM nodes from sysfs and builds one profile per node.
fn scan_sysfs_gpus(root: &Path) -> Vec<DeviceProfile> {
    let nodes = display_gpu_nodes(root);
    if nodes.is_empty() {
        return Vec::new();
    }
    let (mems, _notes) = crate::gpumem::gpu_memory_root(root, &nodes);
    let mut out = Vec::new();
    for (node, mem) in nodes.iter().zip(mems.iter()) {
        let vendor_id =
            read_trimmed(root, &format!("sys/class/drm/{node}/device/vendor")).and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok());
        let vendor = vendor_from_id(vendor_id);
        let pci = crate::gpumem::node_pci_address_root(root, node).map(|p| format!("{:04x}:{:02x}:{:02x}.{}", p.domain, p.bus, p.device, p.function));
        let id = match &pci {
            Some(pci) => format!("gpu:pci:{pci}"),
            None => format!("gpu:{node}"),
        };
        let model = model_from_uevent(root, node, vendor);
        let driver = driver_name(root, node);
        let access_mode = driver_access_mode(root, node, driver.as_deref());
        let mut profile = DeviceProfile::empty(id, DeviceKind::Gpu, vendor, model);
        profile.topology.pci_bus_id = pci;
        profile.topology.peer_to_peer_supported = None;
        profile.driver_name = driver;
        profile.driver_access_mode = access_mode;
        profile.supported_backends = backend_names(vendor);

        let known_display = mem.drives_display;
        profile.topology.display_attached = known_display.unwrap_or(false);
        profile.topology.display_attached_known = known_display.is_some();

        match mem.vram_total_bytes {
            Some(total) => {
                profile.memory.memory_model = MemoryModel::Dedicated;
                profile.memory.dedicated_vram_total_bytes = Some(total);
                profile.memory.dedicated_vram_available_bytes = mem.vram_used_bytes.map(|used| total.saturating_sub(used));
            }
            None => {
                // A missing VRAM counter is not positive evidence of a shared-memory model.
                profile.memory.memory_model = MemoryModel::Unknown;
            }
        }
        profile.utilization_percent = mem.busy_percent;
        out.push(profile);
    }
    out
}

/// Sysfs-based GPU discovery (plan §2.2, builds on ACS-3 `gpumem`).
#[derive(Debug, Clone)]
pub struct SysfsGpuHardwareProvider {
    root: PathBuf,
}

impl Default for SysfsGpuHardwareProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl SysfsGpuHardwareProvider {
    pub fn new() -> Self {
        Self { root: PathBuf::from("/") }
    }

    pub fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    fn probe_sync(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        // A missing DRM tree is normal (headless VM, test root): empty, not an error.
        Ok(HardwareProbeResult { devices: scan_sysfs_gpus(&self.root), partial: false, errors: Vec::new() })
    }
}

#[async_trait]
impl HardwareProvider for SysfsGpuHardwareProvider {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        self.probe_sync()
    }
}

/// Injected NVML probe function. The production implementation is
/// `cfa4_platform::nvml::probe`; tests pass a fake.
pub type NvmlProbeFn = Arc<dyn Fn() -> Result<NvmlProbe, HardwareDiscoveryError> + Send + Sync>;

const NVML_UNCONFIGURED_REASON: &str = "NVML probe source is not wired";

fn is_unconfigured_nvml_note(error: &HardwareDiscoveryError) -> bool {
    matches!(
        error,
        HardwareDiscoveryError::ProviderUnavailable { provider, reason }
            if provider.as_str() == "nvml" && reason.as_str() == NVML_UNCONFIGURED_REASON
    )
}

/// NVIDIA primary adapter through an injected NVML probe.
#[derive(Clone)]
pub struct NvmlGpuHardwareProvider {
    probe: Option<NvmlProbeFn>,
}

impl fmt::Debug for NvmlGpuHardwareProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NvmlGpuHardwareProvider").field("configured", &self.probe.is_some()).finish()
    }
}

impl Default for NvmlGpuHardwareProvider {
    fn default() -> Self {
        Self::unconfigured()
    }
}

impl NvmlGpuHardwareProvider {
    /// A provider with a wired NVML probe source.
    pub fn new<F>(probe: F) -> Self
    where
        F: Fn() -> Result<NvmlProbe, HardwareDiscoveryError> + Send + Sync + 'static,
    {
        Self { probe: Some(Arc::new(probe)) }
    }

    /// A provider without an NVML source; probe reports a typed provider note,
    /// never a fabricated device list.
    pub fn unconfigured() -> Self {
        Self { probe: None }
    }
}

fn nvidia_precisions(major: u8, minor: u8) -> Vec<String> {
    let mut out = vec!["fp32".to_string(), "fp16".to_string()];
    if (major, minor) >= (6, 0) {
        out.push("fp64".to_string());
    }
    if (major, minor) >= (7, 0) {
        out.push("int8".to_string());
    }
    if (major, minor) >= (8, 0) {
        out.push("bf16".to_string());
        out.push("tf32".to_string());
    }
    if (major, minor) >= (8, 9) {
        out.push("fp8".to_string());
    }
    if major >= 10 {
        out.push("fp4".to_string());
    }
    out
}

fn access_mode_from_nvml(mode: Option<NvmlVirtualizationMode>) -> DriverAccessMode {
    match mode {
        Some(NvmlVirtualizationMode::None) => DriverAccessMode::Native,
        Some(
            NvmlVirtualizationMode::Passthrough
            | NvmlVirtualizationMode::VirtualGpu
            | NvmlVirtualizationMode::HostVirtualGpu
            | NvmlVirtualizationMode::HostVsga,
        ) => DriverAccessMode::Virtual,
        Some(NvmlVirtualizationMode::Unknown(_)) | None => DriverAccessMode::Unknown,
    }
}

fn convert_nvml_device(driver_version: Option<&str>, cuda_version: Option<&str>, device: &NvmlDevice) -> DeviceProfile {
    let canonical_pci = device
        .pci_bus_id
        .as_deref()
        .and_then(crate::gpumem::PciAddress::parse)
        .map(|pci| format!("{:04x}:{:02x}:{:02x}.{}", pci.domain, pci.bus, pci.device, pci.function));
    let id = match (&canonical_pci, &device.uuid) {
        (Some(pci), _) => format!("gpu:pci:{pci}"),
        (None, Some(uuid)) => format!("gpu:uuid:{uuid}"),
        (None, None) => format!("gpu:nvml:{}", device.index),
    };
    let model = if device.name.is_empty() { "NVIDIA GPU".to_string() } else { device.name.clone() };
    let mut profile = DeviceProfile::empty(id, DeviceKind::Gpu, Vendor::Nvidia, model);
    profile.uuid = device.uuid.clone();
    profile.topology.pci_bus_id = canonical_pci.or_else(|| device.pci_bus_id.clone());
    profile.topology.display_attached = device.display_attached.unwrap_or(false);
    profile.topology.display_attached_known = device.display_attached.is_some();
    profile.driver_name = Some("NVIDIA".to_string());
    profile.driver_version = driver_version.map(str::to_string);
    profile.runtime_version = cuda_version.map(str::to_string);
    profile.driver_access_mode = access_mode_from_nvml(device.virtualization_mode);
    profile.mig_enabled = device.mig_enabled;
    profile.memory.memory_model = if device.vram_total_bytes.is_some() { MemoryModel::Dedicated } else { MemoryModel::Unknown };
    profile.memory.dedicated_vram_total_bytes = device.vram_total_bytes;
    profile.memory.dedicated_vram_available_bytes = device.available_vram_bytes;
    profile.temperature_celsius = device.temperature_celsius;
    profile.power_watts = device.power_watts;
    profile.utilization_percent = device.utilization_percent;
    if let Some((major, minor)) = device.compute_capability {
        profile.compute.architecture = GpuArchitecture::NvidiaSm { major, minor };
        profile.compute.supported_precisions = nvidia_precisions(major, minor);
        profile.compute.tensor_cores = (major, minor) >= (7, 0);
        profile.compute.ray_tracing = (major, minor) >= (7, 5);
    }
    profile.supported_backends = backend_names(Vendor::Nvidia);
    profile
}

#[async_trait]
impl HardwareProvider for NvmlGpuHardwareProvider {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let Some(source) = &self.probe else {
            return Ok(HardwareProbeResult {
                devices: Vec::new(),
                partial: false,
                errors: vec![HardwareDiscoveryError::ProviderUnavailable { provider: "nvml".into(), reason: NVML_UNCONFIGURED_REASON.into() }],
            });
        };
        match source() {
            Ok(report) => {
                let driver = report.driver_version.as_deref();
                let cuda = report.cuda_version.as_deref();
                let devices = report.devices.iter().map(|device| convert_nvml_device(driver, cuda, device)).collect();
                Ok(HardwareProbeResult { devices, partial: false, errors: Vec::new() })
            }
            Err(error) => Ok(HardwareProbeResult { devices: Vec::new(), partial: true, errors: vec![error] }),
        }
    }
}

/// AMD adapter skeleton through the KFD topology sysfs and ROCm version files (plan §2.2, D10).
#[derive(Debug, Clone)]
pub struct RocmGpuHardwareProvider {
    root: PathBuf,
}

impl Default for RocmGpuHardwareProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl RocmGpuHardwareProvider {
    pub fn new() -> Self {
        Self { root: PathBuf::from("/") }
    }

    pub fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    fn kfd_prop<'a>(props: &'a str, key: &str) -> Option<&'a str> {
        props.lines().find_map(|line| {
            let mut parts = line.split_whitespace();
            if parts.next()? == key { parts.next() } else { None }
        })
    }

    /// KFD `location_id`: bus in bits 8–15, device in bits 3–7, function in
    /// bits 0–2; the PCI domain comes from the separate `domain` property.
    fn pci_from_location(domain: u32, loc: u64) -> Option<String> {
        if loc == 0 {
            return None;
        }
        let bus = ((loc >> 8) & 0xff) as u8;
        let device = ((loc >> 3) & 0x1f) as u8;
        let function = (loc & 0x7) as u8;
        Some(format!("{domain:04x}:{bus:02x}:{device:02x}.{function}"))
    }

    fn probe_sync(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let nodes_dir = self.root.join("sys/class/kfd/kfd/topology/nodes");
        let Ok(entries) = fs::read_dir(&nodes_dir) else {
            return Ok(HardwareProbeResult { devices: Vec::new(), partial: false, errors: Vec::new() });
        };
        let mut nodes: Vec<String> =
            entries.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|name| name.bytes().all(|b| b.is_ascii_digit())).collect();
        nodes.sort_by_key(|n| n.parse::<u64>().ok());

        let version = |rel: &str| read_trimmed(&self.root, rel);
        let driver_version = version("sys/module/amdgpu/version");
        let runtime_version = version("opt/rocm/.info/version");

        let mut out = Vec::new();
        for node in &nodes {
            let Some(props) = read_text(&self.root, &format!("sys/class/kfd/kfd/topology/nodes/{node}/properties")) else {
                continue;
            };
            // CPU nodes have no `gfx_target_version`; only GPU nodes become device profiles.
            let Some(gfx) = Self::kfd_prop(&props, "gfx_target_version").and_then(|s| s.parse::<u32>().ok()).filter(|v| *v > 0) else {
                continue;
            };
            let domain = Self::kfd_prop(&props, "domain").and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
            let pci = Self::kfd_prop(&props, "location_id").and_then(|s| s.parse::<u64>().ok()).and_then(|loc| Self::pci_from_location(domain, loc));
            let id = match &pci {
                Some(pci) => format!("gpu:pci:{pci}"),
                None => format!("gpu:kfd:{node}"),
            };
            let device_id = Self::kfd_prop(&props, "device_id").and_then(|s| s.parse::<u32>().ok());
            let model = match device_id {
                Some(device_id) => format!("AMD GPU 0x{device_id:04x}"),
                None => "Unknown AMD GPU".to_string(),
            };
            let mut profile = DeviceProfile::empty(id, DeviceKind::Gpu, Vendor::Amd, model);
            profile.compute.architecture = GpuArchitecture::AmdGcn { family: format!("gfx_target_version:{gfx}") };
            profile.compute.supported_precisions = vec!["fp32".into(), "fp16".into()];
            profile.topology.pci_bus_id = pci;
            profile.driver_name = Some("amdgpu".into());
            profile.driver_version = driver_version.clone();
            profile.runtime_version = runtime_version.clone();
            profile.driver_access_mode = if Self::kfd_prop(&props, "is_virtual").and_then(|s| s.parse::<u32>().ok()).is_some_and(|v| v > 0) {
                DriverAccessMode::Virtual
            } else {
                DriverAccessMode::Native
            };
            profile.supported_backends = backend_names(Vendor::Amd);
            out.push(profile);
        }
        Ok(HardwareProbeResult { devices: out, partial: false, errors: Vec::new() })
    }
}

#[async_trait]
impl HardwareProvider for RocmGpuHardwareProvider {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        self.probe_sync()
    }
}

/// Intel adapter skeleton: sysfs discovery plus oneAPI/Level Zero/Vulkan capability
/// declarations (plan §3.3, §14.7, D10). Shared memory stays shared, never VRAM.
#[derive(Debug, Clone)]
pub struct IntelGpuHardwareProvider {
    root: PathBuf,
}

impl Default for IntelGpuHardwareProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl IntelGpuHardwareProvider {
    pub fn new() -> Self {
        Self { root: PathBuf::from("/") }
    }

    pub fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    fn probe_sync(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let mut devices: Vec<DeviceProfile> = scan_sysfs_gpus(&self.root).into_iter().filter(|p| p.vendor == Vendor::Intel).collect();
        for profile in &mut devices {
            let generation = match profile.driver_name.as_deref() {
                Some("xe") => "Xe",
                Some("i915") => "Gen",
                _ => "Unknown",
            };
            profile.compute.architecture = GpuArchitecture::IntelXe { generation: generation.to_string() };
            profile.compute.supported_precisions = vec!["fp32".into(), "fp16".into(), "int8".into()];
            profile.supported_backends = backend_names(Vendor::Intel);
            if profile.runtime_version.is_none() {
                profile.runtime_version = read_trimmed(&self.root, "opt/intel/oneapi/version");
            }
            // Shared system memory is tracked only in the shared fields.
            if profile.memory.memory_model == MemoryModel::SharedSystem {
                profile.memory.dedicated_vram_total_bytes = None;
                profile.memory.dedicated_vram_available_bytes = None;
            }
        }
        Ok(HardwareProbeResult { devices, partial: false, errors: Vec::new() })
    }
}

#[async_trait]
impl HardwareProvider for IntelGpuHardwareProvider {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        self.probe_sync()
    }
}

/// Neural processors from `sys/class/accel` (MR-20). A node is an NPU only with a driver this
/// list knows: the `accel` class also holds other accelerators.
#[derive(Debug, Clone)]
pub struct NpuHardwareProvider {
    root: PathBuf,
}

impl Default for NpuHardwareProvider {
    fn default() -> Self {
        Self::new()
    }
}

/// At most this many `accel` entries are looked at.
const MAX_ACCEL_NODES: usize = 64;

impl NpuHardwareProvider {
    pub fn new() -> Self {
        Self { root: PathBuf::from("/") }
    }

    pub fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    fn probe_sync(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        // No `accel` class is the normal case: a machine without an NPU.
        let Ok(entries) = fs::read_dir(self.root.join("sys/class/accel")) else {
            return Ok(HardwareProbeResult { devices: Vec::new(), partial: false, errors: Vec::new() });
        };
        let mut nodes: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.strip_prefix("accel").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
            .take(MAX_ACCEL_NODES)
            .collect();
        nodes.sort();

        let mut devices = Vec::new();
        for node in nodes {
            let uevent = read_text(&self.root, &format!("sys/class/accel/{node}/device/uevent")).unwrap_or_default();
            let field = |key: &str| uevent.lines().find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string())).filter(|v| !v.is_empty());
            let driver = field("DRIVER=");
            // the runtime each driver belongs to; an unknown driver is not counted as an NPU
            let (vendor, backend) = match driver.as_deref() {
                Some("intel_vpu") => (Vendor::Intel, "openvino"),
                Some("amdxdna") => (Vendor::Amd, "vitis_ai"),
                _ => continue,
            };
            let pci = field("PCI_SLOT_NAME=").and_then(|s| crate::gpumem::PciAddress::parse(&s)).map(|p| p.to_string());
            let id = match &pci {
                Some(pci) => format!("npu:pci:{pci}"),
                None => format!("npu:{node}"),
            };
            let model = field("PCI_ID=").unwrap_or_else(|| format!("{vendor:?} NPU"));
            let mut profile = DeviceProfile::empty(id, DeviceKind::Npu, vendor, model);
            profile.topology.pci_bus_id = pci;
            profile.driver_version = driver.as_deref().and_then(|d| read_trimmed(&self.root, &format!("sys/module/{d}/version")));
            profile.driver_name = driver;
            profile.driver_access_mode = DriverAccessMode::Native;
            profile.supported_backends = vec![BackendKind::Other { name: backend.to_string() }];
            devices.push(profile);
        }
        Ok(HardwareProbeResult { devices, partial: false, errors: Vec::new() })
    }
}

#[async_trait]
impl HardwareProvider for NpuHardwareProvider {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        self.probe_sync()
    }
}

/// Applies saved or per-task role assignments to a discovered inventory (plan §14.7).
pub fn apply_role_assignments(devices: &mut [DeviceProfile], assignments: &[DeviceRoleAssignment]) {
    for device in devices {
        device.apply_role_assignments(assignments);
    }
}

fn same_pci(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => match (crate::gpumem::PciAddress::parse(a), crate::gpumem::PciAddress::parse(b)) {
            (Some(a), Some(b)) => a == b,
            _ => a.eq_ignore_ascii_case(b),
        },
        _ => false,
    }
}

/// Whether two profiles describe the same physical GPU.
fn same_device(a: &DeviceProfile, b: &DeviceProfile) -> bool {
    if same_pci(a.topology.pci_bus_id.as_deref(), b.topology.pci_bus_id.as_deref()) {
        return true;
    }
    match (&a.uuid, &b.uuid) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Merges NVML data into a sysfs profile, keeping the sysfs stable id when present.
fn merge_nvml(base: &mut DeviceProfile, nvml: &DeviceProfile) {
    base.uuid = base.uuid.clone().or_else(|| nvml.uuid.clone());
    base.topology.display_attached |= nvml.topology.display_attached;
    base.topology.display_attached_known |= nvml.topology.display_attached_known;
    base.memory.memory_model = if base.memory.memory_model == MemoryModel::Unknown { nvml.memory.memory_model } else { base.memory.memory_model };
    if base.memory.dedicated_vram_total_bytes.is_none() {
        base.memory.dedicated_vram_total_bytes = nvml.memory.dedicated_vram_total_bytes;
    }
    if base.memory.dedicated_vram_available_bytes.is_none() {
        base.memory.dedicated_vram_available_bytes = nvml.memory.dedicated_vram_available_bytes;
    }
    base.compute = nvml.compute.clone();
    base.driver_name = nvml.driver_name.clone().or_else(|| base.driver_name.clone());
    base.driver_version = nvml.driver_version.clone().or_else(|| base.driver_version.clone());
    base.runtime_version = nvml.runtime_version.clone().or_else(|| base.runtime_version.clone());
    if nvml.driver_access_mode == DriverAccessMode::Virtual || base.driver_access_mode == DriverAccessMode::Unknown {
        base.driver_access_mode = nvml.driver_access_mode;
    }
    base.mig_enabled = nvml.mig_enabled;
    base.temperature_celsius = nvml.temperature_celsius.or(base.temperature_celsius);
    base.power_watts = nvml.power_watts.or(base.power_watts);
    base.utilization_percent = nvml.utilization_percent.or(base.utilization_percent);
    if !nvml.supported_backends.is_empty() {
        base.supported_backends = nvml.supported_backends.clone();
    }
}

fn merge_rocm(base: &mut DeviceProfile, rocm: &DeviceProfile) {
    if base.driver_version.is_none() {
        base.driver_version = rocm.driver_version.clone();
    }
    if base.runtime_version.is_none() {
        base.runtime_version = rocm.runtime_version.clone();
    }
    if base.compute.architecture == GpuArchitecture::Unknown {
        base.compute = rocm.compute.clone();
    } else if base.compute.supported_precisions.is_empty() {
        base.compute.supported_precisions = rocm.compute.supported_precisions.clone();
    }
    if base.driver_access_mode == DriverAccessMode::Unknown {
        base.driver_access_mode = rocm.driver_access_mode;
    }
    if !rocm.supported_backends.is_empty() {
        base.supported_backends = rocm.supported_backends.clone();
    }
}

fn merge_intel(base: &mut DeviceProfile, intel: &DeviceProfile) {
    base.compute = intel.compute.clone();
    base.supported_backends = intel.supported_backends.clone();
    if base.driver_name.is_none() {
        base.driver_name = intel.driver_name.clone();
    }
    if base.runtime_version.is_none() {
        base.runtime_version = intel.runtime_version.clone();
    }
    if base.memory.memory_model == MemoryModel::SharedSystem {
        base.memory.dedicated_vram_total_bytes = None;
        base.memory.dedicated_vram_available_bytes = None;
    }
}

/// Aggregates CPU, sysfs GPU, NVML, ROCm and Intel providers (plan §2.3, §6).
#[derive(Clone)]
pub struct CompositeHardwareProvider {
    root: PathBuf,
    pub cpu: CpuHardwareProvider,
    pub gpu: SysfsGpuHardwareProvider,
    pub nvml: NvmlGpuHardwareProvider,
    pub rocm: RocmGpuHardwareProvider,
    pub intel: IntelGpuHardwareProvider,
    pub npu: NpuHardwareProvider,
}

impl fmt::Debug for CompositeHardwareProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompositeHardwareProvider").field("root", &self.root).field("nvml", &self.nvml).finish_non_exhaustive()
    }
}

impl Default for CompositeHardwareProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl CompositeHardwareProvider {
    pub fn new() -> Self {
        Self::with_nvml_source(PathBuf::from("/"), None)
    }

    pub fn with_root(root: PathBuf) -> Self {
        Self::with_nvml_source(root, None)
    }

    /// Builds the composite with an injected NVML probe (production wiring point
    /// for `cfa4_platform::nvml::probe`).
    pub fn with_nvml_probe<F>(root: PathBuf, probe: F) -> Self
    where
        F: Fn() -> Result<NvmlProbe, HardwareDiscoveryError> + Send + Sync + 'static,
    {
        Self::with_nvml_source(root, Some(Arc::new(probe)))
    }

    pub fn with_nvml_source(root: PathBuf, source: Option<NvmlProbeFn>) -> Self {
        let nvml = match source {
            Some(probe) => NvmlGpuHardwareProvider { probe: Some(probe) },
            None => NvmlGpuHardwareProvider::unconfigured(),
        };
        Self {
            cpu: CpuHardwareProvider::with_root(root.clone()),
            gpu: SysfsGpuHardwareProvider::with_root(root.clone()),
            nvml,
            rocm: RocmGpuHardwareProvider::with_root(root.clone()),
            intel: IntelGpuHardwareProvider::with_root(root.clone()),
            npu: NpuHardwareProvider::with_root(root.clone()),
            root,
        }
    }
}

fn collect_part(
    result: Result<HardwareProbeResult, HardwareDiscoveryError>,
    name: &str,
    errors: &mut Vec<HardwareDiscoveryError>,
    partial: &mut bool,
) -> Vec<DeviceProfile> {
    match result {
        Ok(probe) => {
            *partial |= probe.partial;
            for error in probe.errors {
                if is_unconfigured_nvml_note(&error) {
                    continue;
                }
                *partial = true;
                errors.push(error);
            }
            probe.devices
        }
        Err(error) => {
            *partial = true;
            log::warn!("hardware discovery: {name} provider failed: {error}");
            errors.push(error);
            Vec::new()
        }
    }
}

#[async_trait]
impl HardwareProvider for CompositeHardwareProvider {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
        let mut partial = false;
        let mut errors = Vec::new();

        let cpu = collect_part(self.cpu.probe().await, "cpu", &mut errors, &mut partial);
        let mut out = collect_part(self.gpu.probe().await, "sysfs", &mut errors, &mut partial);
        let nvml = collect_part(self.nvml.probe().await, "nvml", &mut errors, &mut partial);
        let rocm = collect_part(self.rocm.probe().await, "rocm", &mut errors, &mut partial);
        let intel = collect_part(self.intel.probe().await, "intel", &mut errors, &mut partial);

        // Start with CPU devices, then merge GPU providers into sysfs entries.
        let mut devices = cpu;
        let mut gpu_devices = out;

        for nvml_profile in nvml {
            if let Some(base) = gpu_devices.iter_mut().find(|d| same_device(d, &nvml_profile)) {
                merge_nvml(base, &nvml_profile);
            } else {
                gpu_devices.push(nvml_profile);
            }
        }
        for rocm_profile in rocm {
            if let Some(base) = gpu_devices.iter_mut().find(|d| same_device(d, &rocm_profile)) {
                merge_rocm(base, &rocm_profile);
            } else {
                gpu_devices.push(rocm_profile);
            }
        }
        for intel_profile in intel {
            if let Some(base) = gpu_devices.iter_mut().find(|d| same_device(d, &intel_profile)) {
                merge_intel(base, &intel_profile);
            } else {
                gpu_devices.push(intel_profile);
            }
        }

        let total_ram = devices.iter().find(|p| p.kind == DeviceKind::Cpu).and_then(|p| p.memory.total_ram_bytes);
        let free_ram = crate::resources::sample_root(&self.root).ram_free_effective_bytes();
        for profile in gpu_devices.iter_mut() {
            profile.memory.total_ram_bytes = total_ram;
            profile.memory.available_ram_bytes = free_ram;
            if profile.memory.memory_model == MemoryModel::SharedSystem {
                profile.memory.shared_system_memory_total_bytes = total_ram;
                profile.memory.shared_system_memory_available_bytes = free_ram;
                profile.memory.dedicated_vram_total_bytes = None;
                profile.memory.dedicated_vram_available_bytes = None;
            }
        }
        out = gpu_devices;
        devices.append(&mut out);
        devices.append(&mut collect_part(self.npu.probe().await, "npu", &mut errors, &mut partial));
        devices.sort_by(|a, b| a.id.cmp(&b.id));

        Ok(HardwareProbeResult { devices, partial, errors })
    }
}

fn sorted_ids(devices: &[DeviceProfile]) -> Vec<&str> {
    let mut ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
    ids.sort_unstable();
    ids
}

/// Name of the device change event (plan §2.2, §7.1).
pub const DEVICE_CHANGE_EVENT: &str = "DEVICE_CHANGE_EVENT";

/// The set of stable device ids changed: which devices appeared and which disappeared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceChangeEvent {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

/// Result of a [`CachedDeviceInventory`] refresh: the current snapshot, the
/// optional change event, and whether the probe was partial with its typed errors.
/// A partial probe never removes a previously known device; only a complete probe
/// can prove that a device disappeared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryRefresh {
    pub devices: Vec<DeviceProfile>,
    pub event: Option<DeviceChangeEvent>,
    pub partial: bool,
    pub errors: Vec<HardwareDiscoveryError>,
}

/// Compares the previous and the new device id sets. `None` when they are equal.
fn device_change(previous: &[DeviceProfile], current: &[DeviceProfile]) -> Option<DeviceChangeEvent> {
    let old = sorted_ids(previous);
    let new = sorted_ids(current);
    if old == new {
        return None;
    }
    let added = new.iter().filter(|id| !old.contains(id)).map(|id| (*id).to_string()).collect();
    let removed = old.iter().filter(|id| !new.contains(id)).map(|id| (*id).to_string()).collect();
    Some(DeviceChangeEvent { added, removed })
}

/// Cached device inventory over any [`HardwareProvider`] (plan §2.2, §6.1, §7.1).
#[derive(Debug)]
pub struct CachedDeviceInventory<P> {
    provider: P,
    devices: Mutex<Option<Vec<DeviceProfile>>>,
    discovery: Mutex<HardwareDiscoveryState>,
    refresh_gate: tokio::sync::Mutex<()>,
}

impl<P: HardwareProvider + Send + Sync> CachedDeviceInventory<P> {
    pub fn new(provider: P) -> Self {
        Self { provider, devices: Mutex::new(None), discovery: Mutex::new(HardwareDiscoveryState::Uninitialized), refresh_gate: tokio::sync::Mutex::new(()) }
    }

    /// Current state of the hardware discovery state machine (plan §7.1).
    pub fn discovery_state(&self) -> HardwareDiscoveryState {
        *self.discovery.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn transition(&self, next: HardwareDiscoveryState) {
        let mut state = self.discovery.lock().unwrap_or_else(PoisonError::into_inner);
        if state.can_transition_to(next) {
            *state = next;
        } else {
            log::warn!("hardware discovery: ignored transition {state:?} -> {next:?}");
        }
    }

    /// Re-probes the provider and stores the snapshot. Returns the devices, the
    /// change event when the device id set differs from the previous snapshot, and
    /// the partial flag with typed errors. A partial probe keeps previously known
    /// devices that are missing from that probe. An error keeps the previous
    /// snapshot and sends no event.
    pub async fn refresh(&self) -> Result<InventoryRefresh, HardwareDiscoveryError> {
        let _gate = self.refresh_gate.lock().await;
        self.transition(HardwareDiscoveryState::Probing);
        let result = match self.provider.probe().await {
            Ok(result) => result,
            Err(error) => {
                self.transition(HardwareDiscoveryState::DiscoveryFailed);
                return Err(error);
            }
        };
        let HardwareProbeResult { devices: probed, partial, errors } = result;
        let (devices, event) = {
            let mut slot = self.devices.lock().unwrap_or_else(PoisonError::into_inner);
            let mut next = probed;
            if partial && let Some(previous) = slot.as_deref() {
                for old in previous {
                    if !next.iter().any(|device| device.id == old.id) {
                        let mut kept = old.clone();
                        kept.is_available = false;
                        next.push(kept);
                    }
                }
            }
            let event = slot.as_deref().and_then(|prev| device_change(prev, &next));
            *slot = Some(next.clone());
            (next, event)
        };
        if partial {
            self.transition(HardwareDiscoveryState::PartialResult);
        }
        self.transition(HardwareDiscoveryState::Normalizing);
        self.transition(HardwareDiscoveryState::CapabilityCheck);
        self.transition(HardwareDiscoveryState::Ready);
        if event.is_some() {
            self.transition(HardwareDiscoveryState::Probing);
        }
        Ok(InventoryRefresh { devices, event, partial, errors })
    }

    /// Dynamic device monitoring (plan §2.2, §7.1).
    pub async fn monitor(&self, interval: Duration, events: UnboundedSender<DeviceChangeEvent>) {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            match self.refresh().await {
                Ok(refresh) => {
                    if refresh.partial {
                        log::warn!("device monitor partial probe: {:?}", refresh.errors);
                    }
                    if let Some(event) = refresh.event {
                        log::info!("{DEVICE_CHANGE_EVENT}: added {:?}, removed {:?}", event.added, event.removed);
                        if events.send(event).is_err() {
                            return;
                        }
                    }
                }
                Err(error) => log::warn!("device monitor probe failed: {error}"),
            }
        }
    }
}

#[async_trait]
impl<P: HardwareProvider + Send + Sync> DeviceInventory for CachedDeviceInventory<P> {
    async fn list_devices(&self) -> Result<Vec<DeviceProfile>, HardwareDiscoveryError> {
        let cached = self.devices.lock().unwrap_or_else(PoisonError::into_inner).clone();
        match cached {
            Some(devices) => Ok(devices),
            None => self.refresh().await.map(|refresh| refresh.devices),
        }
    }
}

#[cfg(test)]
fn parse_node(name: &str) -> Option<String> {
    let pci = crate::gpumem::PciAddress::parse(name)?;
    Some(format!("{:04x}:{:02x}:{:02x}.{}", pci.domain, pci.bus, pci.device, pci.function))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use cfa4_ai_runtime_api::{GpuRole, RoleSource};

    fn fake_root(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("cfa4-tasks-hw-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[tokio::test]
    async fn cpu_provider_reads_proc() {
        let root = fake_root("cpu");
        fs::create_dir_all(root.join("proc")).unwrap();
        fs::write(root.join("proc/cpuinfo"), "processor\t: 0\nmodel name\t: Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz\n\ncore id\t\t: 0\n").unwrap();
        fs::write(root.join("proc/meminfo"), "MemTotal:       32768000 kB\nMemAvailable:   10000000 kB\n").unwrap();
        fs::create_dir_all(root.join("sys/devices/system/node/node0")).unwrap();

        let result = CpuHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        assert_eq!(result.devices.len(), 1);
        let d = &result.devices[0];
        assert_eq!(d.id, "cpu:0");
        assert_eq!(d.kind, DeviceKind::Cpu);
        assert!(matches!(d.vendor, Vendor::Intel));
        assert!(d.model.contains("i7-9700K"));
        assert_eq!(d.memory.total_ram_bytes, Some(32768000 * 1024));
        assert_eq!(d.memory.dedicated_vram_total_bytes, None);
        assert_eq!(d.memory.memory_model, MemoryModel::SharedSystem);
        assert_eq!(d.topology.numa_node, Some(0));
        assert!(d.is_available);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn cpu_provider_handles_missing_files() {
        let root = fake_root("cpu-missing");
        let result = CpuHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        assert_eq!(result.devices.len(), 1);
        assert_eq!(result.devices[0].memory.total_ram_bytes, None);
        assert!(result.devices[0].model.contains("Unknown"));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn gpu_provider_returns_empty_without_drm() {
        let root = fake_root("gpu-empty");
        let result = SysfsGpuHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        assert!(result.devices.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    fn make_gpu(root: &Path, name: &str, vendor_id: &str, pci_id: &str, vram: Option<u64>, driver: Option<&str>) {
        use std::os::unix::fs::symlink;
        let pci_dir = root.join(format!("sys/devices/pci0000:00/{name}"));
        fs::create_dir_all(&pci_dir).unwrap();
        fs::write(pci_dir.join("vendor"), format!("{vendor_id}\n")).unwrap();
        fs::write(pci_dir.join("uevent"), format!("PCI_ID={pci_id}\n")).unwrap();
        if let Some(vram) = vram {
            fs::write(pci_dir.join("mem_info_vram_total"), format!("{vram}\n")).unwrap();
        }
        let drm = root.join("sys/class/drm/renderD128");
        fs::create_dir_all(&drm).unwrap();
        symlink(&pci_dir, drm.join("device")).unwrap();
        if let Some(driver) = driver {
            let drv_dir = root.join(format!("sys/bus/pci/drivers/{driver}"));
            fs::create_dir_all(&drv_dir).unwrap();
            symlink(&drv_dir, pci_dir.join("driver")).unwrap();
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sysfs_provider_keeps_amd_dedicated_vram_and_intel_unknown_memory_apart() {
        let root = fake_root("sysfs-mem");
        make_gpu(&root, "0000:03:00.0", "0x1002", "1002:7550", Some(16_000_000_000), Some("amdgpu"));
        let intel_pci = root.join("sys/devices/pci0000:00/0000:00:02.0");
        fs::create_dir_all(&intel_pci).unwrap();
        fs::write(intel_pci.join("vendor"), "0x8086\n").unwrap();
        fs::write(intel_pci.join("uevent"), "PCI_ID=8086:9A49\n").unwrap();
        let drm2 = root.join("sys/class/drm/renderD129");
        fs::create_dir_all(&drm2).unwrap();
        std::os::unix::fs::symlink(&intel_pci, drm2.join("device")).unwrap();

        let result = SysfsGpuHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        let amd = result.devices.iter().find(|d| d.vendor == Vendor::Amd).unwrap();
        assert_eq!(amd.memory.memory_model, MemoryModel::Dedicated);
        assert_eq!(amd.memory.dedicated_vram_total_bytes, Some(16_000_000_000));
        assert_eq!(amd.memory.dedicated_vram_available_bytes, None, "no used counter: available stays unknown");

        let intel = result.devices.iter().find(|d| d.vendor == Vendor::Intel).unwrap();
        assert_eq!(intel.memory.memory_model, MemoryModel::Unknown, "missing VRAM counter and Intel vendor do not prove a shared model");
        assert_eq!(intel.memory.dedicated_vram_total_bytes, None);
        assert_eq!(intel.memory.shared_system_memory_total_bytes, None, "filled from RAM by the composite");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sysfs_provider_keeps_card_only_gpu_beside_render_gpu() {
        use std::os::unix::fs::symlink;
        let root = fake_root("sysfs-card-only");
        let nvidia_pci = root.join("sys/devices/pci0000:00/0000:07:00.0");
        fs::create_dir_all(&nvidia_pci).unwrap();
        fs::write(nvidia_pci.join("vendor"), "0x10de\n").unwrap();
        fs::write(nvidia_pci.join("uevent"), "PCI_ID=10DE:24B0\n").unwrap();
        let card = root.join("sys/class/drm/card0");
        fs::create_dir_all(&card).unwrap();
        symlink(&nvidia_pci, card.join("device")).unwrap();

        let amd_pci = root.join("sys/devices/pci0000:00/0000:03:00.0");
        fs::create_dir_all(&amd_pci).unwrap();
        fs::write(amd_pci.join("vendor"), "0x1002\n").unwrap();
        fs::write(amd_pci.join("uevent"), "PCI_ID=1002:7550\n").unwrap();
        let render = root.join("sys/class/drm/renderD128");
        fs::create_dir_all(&render).unwrap();
        symlink(&amd_pci, render.join("device")).unwrap();
        let amd_card = root.join("sys/class/drm/card1");
        fs::create_dir_all(&amd_card).unwrap();
        symlink(&amd_pci, amd_card.join("device")).unwrap();

        let result = SysfsGpuHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        let ids: Vec<&str> = result.devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids.len(), 2, "card-only NVIDIA GPU is kept and AMD is represented once by its render node");
        assert!(ids.contains(&"gpu:pci:0000:07:00.0"));
        assert!(ids.contains(&"gpu:pci:0000:03:00.0"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn nvml_conversion_maps_capabilities_and_virtual_driver() {
        let mut device = NvmlDevice {
            index: 0,
            name: "NVIDIA RTX A1000".into(),
            uuid: Some("GPU-123".into()),
            pci_bus_id: Some("0000:a1:00.0".into()),
            vram_total_bytes: Some(8 << 30),
            available_vram_bytes: Some(6 << 30),
            compute_capability: Some((8, 6)),
            display_attached: Some(true),
            virtualization_mode: Some(NvmlVirtualizationMode::VirtualGpu),
            mig_enabled: Some(false),
            ..NvmlDevice::default()
        };
        device.temperature_celsius = Some(40);
        let profile = convert_nvml_device(Some("620.73.04"), Some("13.4"), &device);
        assert_eq!(profile.vendor, Vendor::Nvidia);
        assert_eq!(profile.id, "gpu:pci:0000:a1:00.0");
        let mut no_pci = device.clone();
        no_pci.pci_bus_id = None;
        assert_eq!(convert_nvml_device(None, None, &no_pci).id, "gpu:uuid:GPU-123");
        assert_eq!(profile.compute.architecture, GpuArchitecture::NvidiaSm { major: 8, minor: 6 });
        assert!(profile.compute.supported_precisions.contains(&"bf16".into()));
        assert!(!profile.compute.supported_precisions.contains(&"fp8".into()));
        assert!(profile.compute.tensor_cores);
        assert!(profile.compute.ray_tracing);
        assert_eq!(profile.memory.dedicated_vram_total_bytes, Some(8 << 30));
        assert_eq!(profile.memory.dedicated_vram_available_bytes, Some(6 << 30));
        assert_eq!(profile.memory.shared_system_memory_total_bytes, None);
        assert_eq!(profile.driver_access_mode, DriverAccessMode::Virtual);
        assert_eq!(profile.driver_version.as_deref(), Some("620.73.04"));
        assert_eq!(profile.runtime_version.as_deref(), Some("13.4"));
        assert_eq!(profile.mig_enabled, Some(false));
        assert!(profile.is_display_protected());
        assert_eq!(profile.effective_role(), GpuRole::Display);
        assert_eq!(access_mode_from_nvml(Some(NvmlVirtualizationMode::None)), DriverAccessMode::Native);
        assert_eq!(access_mode_from_nvml(Some(NvmlVirtualizationMode::Passthrough)), DriverAccessMode::Virtual);
        assert_eq!(access_mode_from_nvml(None), DriverAccessMode::Unknown);
    }

    #[tokio::test]
    async fn nvml_provider_uses_injected_source_and_reports_typed_failure() {
        let provider = NvmlGpuHardwareProvider::new(|| Err(HardwareDiscoveryError::ProviderUnavailable { provider: "nvml".into(), reason: "no lib".into() }));
        let result = provider.probe().await.unwrap();
        assert!(result.devices.is_empty());
        assert!(result.partial, "configured NVML failure makes the provider result partial");
        assert!(matches!(result.errors[0], HardwareDiscoveryError::ProviderUnavailable { .. }));

        let provider = NvmlGpuHardwareProvider::new(|| {
            Ok(NvmlProbe {
                driver_version: Some("620.73.04".into()),
                cuda_version: Some("13.4".into()),
                devices: vec![NvmlDevice {
                    index: 0,
                    name: "NVIDIA RTX A4000".into(),
                    uuid: Some("GPU-A4000".into()),
                    pci_bus_id: Some("0000:07:00.0".into()),
                    compute_capability: Some((8, 6)),
                    vram_total_bytes: Some(16 << 30),
                    ..NvmlDevice::default()
                }],
            })
        });
        let result = provider.probe().await.unwrap();
        assert_eq!(result.devices.len(), 1);
        assert_eq!(result.devices[0].vendor, Vendor::Nvidia);
        assert_eq!(result.devices[0].driver_version.as_deref(), Some("620.73.04"));
    }

    #[tokio::test]
    async fn rocm_provider_reads_kfd_topology() {
        let root = fake_root("rocm");
        let node = root.join("sys/class/kfd/kfd/topology/nodes/1");
        fs::create_dir_all(&node).unwrap();
        fs::write(node.join("properties"), "cpu_cores_count 0\nvendor_id 4098\ndevice_id 30032\ngfx_target_version 110000\ndomain 1\nlocation_id 768\n")
            .unwrap();
        fs::create_dir_all(root.join("sys/module/amdgpu")).unwrap();
        fs::write(root.join("sys/module/amdgpu/version"), "6.16.0\n").unwrap();
        fs::create_dir_all(root.join("opt/rocm/.info")).unwrap();
        fs::write(root.join("opt/rocm/.info/version"), "6.4.1\n").unwrap();

        let result = RocmGpuHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        assert_eq!(result.devices.len(), 1);
        let d = &result.devices[0];
        assert_eq!(d.id, "gpu:pci:0001:03:00.0");
        assert_eq!(d.vendor, Vendor::Amd);
        assert!(d.model.contains("0x7550"));
        assert_eq!(d.topology.pci_bus_id.as_deref(), Some("0001:03:00.0"));
        assert_eq!(d.compute.architecture, GpuArchitecture::AmdGcn { family: "gfx_target_version:110000".to_string() });
        assert_eq!(d.driver_version.as_deref(), Some("6.16.0"));
        assert_eq!(d.runtime_version.as_deref(), Some("6.4.1"));
        assert_eq!(d.memory.dedicated_vram_total_bytes, None);
        assert!(d.supported_backends.contains(&BackendKind::Rocm));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn rocm_provider_skips_cpu_nodes_and_missing_tree() {
        let root = fake_root("rocm-empty");
        assert!(RocmGpuHardwareProvider::with_root(root.clone()).probe().await.unwrap().devices.is_empty());

        let node = root.join("sys/class/kfd/kfd/topology/nodes/0");
        fs::create_dir_all(&node).unwrap();
        fs::write(node.join("properties"), "vendor_id 4098\ngfx_target_version 0\nlocation_id 0\n").unwrap();
        assert!(RocmGpuHardwareProvider::with_root(root.clone()).probe().await.unwrap().devices.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn intel_provider_declares_backends_without_inferring_shared_memory() {
        #[cfg(unix)]
        {
            let root = fake_root("intel");
            make_gpu(&root, "0000:00:02.0", "0x8086", "8086:9A49", None, Some("xe"));
            let provider = IntelGpuHardwareProvider::with_root(root.clone());
            let result = provider.probe().await.unwrap();
            assert_eq!(result.devices.len(), 1);
            let d = &result.devices[0];
            assert_eq!(d.vendor, Vendor::Intel);
            assert_eq!(d.memory.memory_model, MemoryModel::Unknown, "no positive memory-model evidence");
            assert_eq!(d.memory.dedicated_vram_total_bytes, None);
            assert_eq!(d.memory.shared_system_memory_total_bytes, None);
            assert!(matches!(d.compute.architecture, GpuArchitecture::IntelXe { .. }));
            assert!(d.supported_backends.iter().any(|b| matches!(b, BackendKind::Other { name } if name == "level_zero")));
            assert!(d.supported_backends.contains(&BackendKind::Vulkan));
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn composite_merges_vendors_and_fills_system_ram() {
        use std::os::unix::fs::symlink;
        let root = fake_root("composite-mixed");
        fs::create_dir_all(root.join("proc")).unwrap();
        fs::write(root.join("proc/cpuinfo"), "processor\t: 0\nmodel name\t: AMD Ryzen 9\n").unwrap();
        fs::write(root.join("proc/meminfo"), "MemTotal:       32000000 kB\nMemAvailable:   20000000 kB\n").unwrap();
        // AMD GPU with sysfs + KFD merge.
        let amd_pci = root.join("sys/devices/pci0000:00/0000:03:00.0");
        fs::create_dir_all(&amd_pci).unwrap();
        fs::write(amd_pci.join("vendor"), "0x1002\n").unwrap();
        fs::write(amd_pci.join("uevent"), "PCI_ID=1002:7550\n").unwrap();
        fs::write(amd_pci.join("mem_info_vram_total"), "16000000000\n").unwrap();
        let drm = root.join("sys/class/drm/renderD128");
        fs::create_dir_all(&drm).unwrap();
        symlink(&amd_pci, drm.join("device")).unwrap();
        let node = root.join("sys/class/kfd/kfd/topology/nodes/1");
        fs::create_dir_all(&node).unwrap();
        fs::write(node.join("properties"), "vendor_id 4098\ndevice_id 30032\ngfx_target_version 110000\nlocation_id 768\n").unwrap();
        fs::create_dir_all(root.join("sys/module/amdgpu")).unwrap();
        fs::write(root.join("sys/module/amdgpu/version"), "6.16.0\n").unwrap();
        fs::create_dir_all(root.join("opt/rocm/.info")).unwrap();
        fs::write(root.join("opt/rocm/.info/version"), "6.4.1\n").unwrap();
        // Intel iGPU with shared memory.
        let intel_pci = root.join("sys/devices/pci0000:00/0000:00:02.0");
        fs::create_dir_all(&intel_pci).unwrap();
        fs::write(intel_pci.join("vendor"), "0x8086\n").unwrap();
        fs::write(intel_pci.join("uevent"), "PCI_ID=8086:9A49\n").unwrap();
        let drm2 = root.join("sys/class/drm/renderD129");
        fs::create_dir_all(&drm2).unwrap();
        symlink(&intel_pci, drm2.join("device")).unwrap();

        let result = CompositeHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        let amd_gpus: Vec<&DeviceProfile> = result.devices.iter().filter(|d| d.kind == DeviceKind::Gpu && d.vendor == Vendor::Amd).collect();
        assert_eq!(amd_gpus.len(), 1, "sysfs and ROCm entries merge by PCI");
        assert_eq!(amd_gpus[0].memory.dedicated_vram_total_bytes, Some(16_000_000_000));
        assert_eq!(amd_gpus[0].driver_version.as_deref(), Some("6.16.0"));
        assert_eq!(amd_gpus[0].compute.architecture, GpuArchitecture::AmdGcn { family: "gfx_target_version:110000".to_string() });

        let intel = result.devices.iter().find(|d| d.kind == DeviceKind::Gpu && d.vendor == Vendor::Intel).unwrap();
        assert_eq!(intel.memory.memory_model, MemoryModel::Unknown, "missing counter does not prove shared model");
        assert_eq!(intel.memory.dedicated_vram_total_bytes, None);
        assert_eq!(intel.memory.shared_system_memory_total_bytes, None);
        assert_eq!(intel.memory.total_ram_bytes, Some(32_000_000 * 1024), "system RAM is reported separately");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn composite_merges_nvml_into_sysfs_nvidia_gpu() {
        use std::os::unix::fs::symlink;
        let root = fake_root("composite-nvml");
        fs::create_dir_all(root.join("proc")).unwrap();
        fs::write(root.join("proc/cpuinfo"), "processor\t: 0\nmodel name\t: Intel Xeon\n").unwrap();
        fs::write(root.join("proc/meminfo"), "MemTotal:       32000000 kB\n").unwrap();
        let pci = root.join("sys/devices/pci0000:00/0000:07:00.0");
        fs::create_dir_all(&pci).unwrap();
        fs::write(pci.join("vendor"), "0x10de\n").unwrap();
        fs::write(pci.join("uevent"), "PCI_ID=10DE:24B0\n").unwrap();
        let drm = root.join("sys/class/drm/renderD128");
        fs::create_dir_all(&drm).unwrap();
        symlink(&pci, drm.join("device")).unwrap();

        let provider = CompositeHardwareProvider::with_nvml_probe(root.clone(), || {
            Ok(NvmlProbe {
                driver_version: Some("620.73.04".into()),
                cuda_version: Some("13.4".into()),
                devices: vec![NvmlDevice {
                    index: 0,
                    name: "NVIDIA RTX A4000".into(),
                    uuid: Some("GPU-A4000".into()),
                    pci_bus_id: Some("00000000:07:00.0".into()),
                    vram_total_bytes: Some(16 << 30),
                    available_vram_bytes: Some(15 << 30),
                    compute_capability: Some((8, 6)),
                    display_attached: Some(false),
                    virtualization_mode: Some(NvmlVirtualizationMode::None),
                    ..NvmlDevice::default()
                }],
            })
        });
        let result = provider.probe().await.unwrap();
        let nvidia: Vec<&DeviceProfile> = result.devices.iter().filter(|d| d.vendor == Vendor::Nvidia).collect();
        assert_eq!(nvidia.len(), 1, "NVML and sysfs merge by normalized PCI address");
        let gpu = nvidia[0];
        assert_eq!(gpu.id, "gpu:pci:0000:07:00.0");
        assert_eq!(gpu.uuid.as_deref(), Some("GPU-A4000"));
        assert_eq!(gpu.memory.dedicated_vram_total_bytes, Some(16 << 30));
        assert_eq!(gpu.memory.dedicated_vram_available_bytes, Some(15 << 30));
        assert_eq!(gpu.driver_version.as_deref(), Some("620.73.04"));
        assert_eq!(gpu.runtime_version.as_deref(), Some("13.4"));
        assert_eq!(gpu.driver_access_mode, DriverAccessMode::Native);
        assert_eq!(gpu.compute.architecture, GpuArchitecture::NvidiaSm { major: 8, minor: 6 });

        let _ = fs::remove_dir_all(&root);
    }

    struct FakeProvider {
        ids: Mutex<Option<Vec<String>>>,
        probes: AtomicUsize,
        partial: Mutex<bool>,
        errors: Mutex<Vec<HardwareDiscoveryError>>,
    }

    impl FakeProvider {
        fn new(ids: &[&str]) -> Self {
            Self {
                ids: Mutex::new(Some(ids.iter().map(|s| s.to_string()).collect())),
                probes: 0.into(),
                partial: Mutex::new(false),
                errors: Mutex::new(Vec::new()),
            }
        }

        fn set_partial(&self, partial: bool) {
            *self.partial.lock().unwrap_or_else(PoisonError::into_inner) = partial;
        }

        fn set_errors(&self, errors: Vec<HardwareDiscoveryError>) {
            *self.errors.lock().unwrap_or_else(PoisonError::into_inner) = errors;
        }

        fn set(&self, ids: Option<&[&str]>) {
            let mut slot = self.ids.lock().unwrap_or_else(PoisonError::into_inner);
            *slot = ids.map(|list| list.iter().map(|s| s.to_string()).collect());
        }

        fn probes(&self) -> usize {
            self.probes.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl HardwareProvider for FakeProvider {
        async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
            self.probes.fetch_add(1, Ordering::SeqCst);
            let slot = self.ids.lock().unwrap_or_else(PoisonError::into_inner);
            let partial = *self.partial.lock().unwrap_or_else(PoisonError::into_inner);
            let errors = self.errors.lock().unwrap_or_else(PoisonError::into_inner).clone();
            match slot.as_ref() {
                Some(ids) => Ok(HardwareProbeResult {
                    devices: ids.iter().map(|id| DeviceProfile::empty(id.clone(), DeviceKind::Gpu, Vendor::Unknown, "fake".to_string())).collect(),
                    partial,
                    errors,
                }),
                None => Err(HardwareDiscoveryError::ProviderUnavailable { provider: "fake".into(), reason: "fake failure".into() }),
            }
        }
    }

    #[tokio::test]
    async fn inventory_caches_and_detects_device_change() {
        let provider = FakeProvider::new(&["gpu:0"]);
        let inventory = CachedDeviceInventory::new(provider);

        let devices = inventory.list_devices().await.unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(inventory.provider.probes(), 1);

        let devices = inventory.list_devices().await.unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(inventory.provider.probes(), 1, "second list uses the cached snapshot");

        let refresh = inventory.refresh().await.unwrap();
        assert!(refresh.event.is_none());
        assert!(!refresh.partial);
        assert!(refresh.errors.is_empty());

        inventory.provider.set(Some(&["gpu:0", "gpu:1"]));
        let refresh = inventory.refresh().await.unwrap();
        assert_eq!(refresh.event, Some(DeviceChangeEvent { added: vec!["gpu:1".into()], removed: vec![] }));
        assert_eq!(refresh.devices.len(), 2);
    }

    #[tokio::test]
    async fn discovery_state_follows_probe_failure_and_change() {
        use HardwareDiscoveryState::*;
        let provider = FakeProvider::new(&["gpu:0"]);
        let inventory = CachedDeviceInventory::new(provider);
        assert_eq!(inventory.discovery_state(), Uninitialized);

        inventory.refresh().await.unwrap();
        assert_eq!(inventory.discovery_state(), Ready);

        inventory.provider.set(None);
        assert!(inventory.refresh().await.is_err());
        assert_eq!(inventory.discovery_state(), DiscoveryFailed);

        inventory.provider.set(Some(&["gpu:0", "gpu:1"]));
        let refresh = inventory.refresh().await.unwrap();
        assert!(refresh.event.is_some());
        assert_eq!(inventory.discovery_state(), Probing, "DEVICE_CHANGE_EVENT requires a new probe");

        let refresh = inventory.refresh().await.unwrap();
        assert!(refresh.event.is_none());
        assert_eq!(inventory.discovery_state(), Ready);
    }

    #[tokio::test]
    async fn partial_probe_keeps_missing_devices_exposes_errors_and_is_normalized() {
        let provider = FakeProvider::new(&["gpu:0", "gpu:1"]);
        let inventory = CachedDeviceInventory::new(provider);
        assert_eq!(inventory.refresh().await.unwrap().devices.len(), 2);

        inventory.provider.set(Some(&["gpu:0"]));
        inventory.provider.set_partial(true);
        let error = HardwareDiscoveryError::ProviderUnavailable { provider: "nvml".into(), reason: "init failed".into() };
        inventory.provider.set_errors(vec![error.clone()]);
        let refresh = inventory.refresh().await.unwrap();
        assert!(refresh.partial);
        assert_eq!(refresh.errors, vec![error]);
        assert_eq!(refresh.devices.len(), 2, "missing older device is kept during a partial probe");
        let kept = refresh.devices.iter().find(|device| device.id == "gpu:1").unwrap();
        assert!(!kept.is_available, "a device only carried forward from a partial probe is unavailable");
        assert!(refresh.event.is_none(), "a partial probe cannot prove removal");
        assert_eq!(inventory.discovery_state(), HardwareDiscoveryState::Ready);

        inventory.provider.set_partial(false);
        inventory.provider.set_errors(Vec::new());
        let refresh = inventory.refresh().await.unwrap();
        assert!(!refresh.partial);
        assert_eq!(refresh.event, Some(DeviceChangeEvent { added: vec![], removed: vec!["gpu:1".into()] }), "full probe confirms removal");

        inventory.provider.set(Some(&["gpu:0", "gpu:1"]));
        let refresh = inventory.refresh().await.unwrap();
        let available = refresh.devices.iter().find(|device| device.id == "gpu:1").unwrap();
        assert!(available.is_available, "a later successful probe makes the device available again");
    }

    #[tokio::test]
    async fn role_assignments_are_applied_and_display_protection_preserved() {
        let mut devices = vec![DeviceProfile::empty("gpu:0".into(), DeviceKind::Gpu, Vendor::Nvidia, "NVIDIA RTX A1000".into())];
        devices[0].topology.display_attached = true;
        devices[0].topology.display_attached_known = true;
        apply_role_assignments(&mut devices, &[DeviceRoleAssignment { device_id: "gpu:0".into(), role: GpuRole::Compute }]);
        assert_eq!(devices[0].role, GpuRole::Compute);
        assert_eq!(devices[0].role_source, RoleSource::UserSetting);
        assert!(devices[0].is_display_protected(), "display attachment still protects the card");
    }

    #[test]
    fn pci_normalization_helpers() {
        assert_eq!(parse_node("0000:07:00.0").as_deref(), Some("0000:07:00.0"));
        assert!(same_pci(Some("00000000:07:00.0"), Some("0000:07:00.0")));
        assert!(!same_pci(Some("0000:07:00.0"), Some("0000:a1:00.0")));
    }

    #[test]
    fn memlock_uses_soft_limit_and_actual_unit() {
        let root = fake_root("limits");
        fs::create_dir_all(root.join("proc/self")).unwrap();
        fs::write(root.join("proc/self/limits"), "Max locked memory        65536                65536                bytes\n").unwrap();
        assert_eq!(memlock_limit_bytes(&root), Some(65536));
        fs::write(root.join("proc/self/limits"), "Max locked memory        64                   128                  kilobytes\n").unwrap();
        assert_eq!(memlock_limit_bytes(&root), Some(65536));
        fs::write(root.join("proc/self/limits"), "Max locked memory        unlimited            unlimited            bytes\n").unwrap();
        assert_eq!(memlock_limit_bytes(&root), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn merge_nvml_keeps_known_driver_access_mode() {
        let mut base = DeviceProfile::empty("gpu:pci:0000:07:00.0".into(), DeviceKind::Gpu, Vendor::Nvidia, "base".into());
        base.driver_access_mode = DriverAccessMode::Virtual;
        let mut nvml = DeviceProfile::empty("gpu:pci:0000:07:00.0".into(), DeviceKind::Gpu, Vendor::Nvidia, "nvml".into());
        nvml.driver_access_mode = DriverAccessMode::Unknown;
        merge_nvml(&mut base, &nvml);
        assert_eq!(base.driver_access_mode, DriverAccessMode::Virtual);

        let mut unknown = DeviceProfile::empty("gpu:pci:0000:07:00.0".into(), DeviceKind::Gpu, Vendor::Nvidia, "base".into());
        unknown.driver_access_mode = DriverAccessMode::Unknown;
        nvml.driver_access_mode = DriverAccessMode::Native;
        merge_nvml(&mut unknown, &nvml);
        assert_eq!(unknown.driver_access_mode, DriverAccessMode::Native);

        let mut native_base = DeviceProfile::empty("gpu:pci:0000:07:00.0".into(), DeviceKind::Gpu, Vendor::Nvidia, "base".into());
        native_base.driver_access_mode = DriverAccessMode::Native;
        nvml.driver_access_mode = DriverAccessMode::Virtual;
        merge_nvml(&mut native_base, &nvml);
        assert_eq!(native_base.driver_access_mode, DriverAccessMode::Virtual, "NVML virtual mode wins over sysfs native inference");

        nvml.driver_access_mode = DriverAccessMode::Native;
        merge_nvml(&mut native_base, &nvml);
        assert_eq!(native_base.driver_access_mode, DriverAccessMode::Virtual, "known virtual mode is never downgraded by another source");
    }

    #[tokio::test]
    async fn composite_keeps_configured_nvml_failure_and_marks_partial() {
        let root = fake_root("composite-nvml-fail");
        fs::create_dir_all(root.join("proc")).unwrap();
        let provider = CompositeHardwareProvider::with_nvml_probe(root.clone(), || {
            Err(HardwareDiscoveryError::ProviderUnavailable { provider: "nvml".into(), reason: "nvmlInit failed".into() })
        });
        let result = provider.probe().await.unwrap();
        assert!(result.partial);
        assert!(result.errors.iter().any(|error| matches!(
            error,
            HardwareDiscoveryError::ProviderUnavailable { provider, reason }
                if provider == "nvml" && reason == "nvmlInit failed"
        )));
        assert!(result.devices.iter().any(|d| d.kind == DeviceKind::Cpu), "other providers still return devices");
        let _ = fs::remove_dir_all(&root);

        let root = fake_root("composite-nvml-unconfigured");
        fs::create_dir_all(root.join("proc")).unwrap();
        let result = CompositeHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        assert!(!result.partial);
        assert!(result.errors.is_empty(), "the intentional unconfigured-source note is not a probe failure");
        let _ = fs::remove_dir_all(&root);
    }

    struct SlowProbeProvider {
        in_flight: AtomicUsize,
        max_in_flight: AtomicUsize,
    }

    #[async_trait]
    impl HardwareProvider for SlowProbeProvider {
        async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError> {
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(25)).await;
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            Ok(HardwareProbeResult {
                devices: vec![DeviceProfile::empty("gpu:0".into(), DeviceKind::Gpu, Vendor::Unknown, "fake".into())],
                partial: false,
                errors: Vec::new(),
            })
        }
    }

    #[tokio::test]
    async fn concurrent_refresh_is_serialized() {
        let inventory = CachedDeviceInventory::new(SlowProbeProvider { in_flight: AtomicUsize::new(0), max_in_flight: AtomicUsize::new(0) });
        let (first, second) = tokio::join!(inventory.refresh(), inventory.refresh());
        assert!(first.is_ok() && second.is_ok());
        assert_eq!(inventory.provider.max_in_flight.load(Ordering::SeqCst), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "physical test: requires an AMD GPU with amdgpu/ROCm"]
    async fn live_rocm_provider_profile_matches_system() {
        let result = RocmGpuHardwareProvider::new().probe().await.unwrap();
        assert!(!result.devices.is_empty(), "no AMD GPU profile discovered through KFD/sysfs");
        for device in &result.devices {
            assert_eq!(device.vendor, Vendor::Amd);
            assert!(device.topology.pci_bus_id.is_some(), "AMD profile has no PCI bus id");
            println!("{device:#?}");
        }
        let merged = CompositeHardwareProvider::new().probe().await.unwrap();
        for device in &result.devices {
            let pci = device.topology.pci_bus_id.as_deref();
            let matches: Vec<&DeviceProfile> = merged
                .devices
                .iter()
                .filter(|candidate| {
                    candidate.kind == DeviceKind::Gpu && candidate.vendor == Vendor::Amd && same_pci(candidate.topology.pci_bus_id.as_deref(), pci)
                })
                .collect();
            assert_eq!(matches.len(), 1, "composite must contain exactly one profile per ROCm PCI id {pci:?}");
            println!("merged AMD profile for {pci:?}:\n{:#?}", matches[0]);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "physical test: requires an Intel GPU with xe/i915"]
    async fn live_intel_provider_profile_matches_system() {
        let result = IntelGpuHardwareProvider::new().probe().await.unwrap();
        assert!(!result.devices.is_empty(), "no Intel GPU profile discovered through sysfs");
        for device in &result.devices {
            assert_eq!(device.vendor, Vendor::Intel);
            assert!(device.topology.pci_bus_id.is_some(), "Intel profile has no PCI bus id");
            println!("{device:#?}");
        }
        let merged = CompositeHardwareProvider::new().probe().await.unwrap();
        let intel: Vec<&DeviceProfile> = merged.devices.iter().filter(|d| d.kind == DeviceKind::Gpu && d.vendor == Vendor::Intel).collect();
        assert_eq!(intel.len(), result.devices.len(), "composite must merge Intel provider profiles one-to-one by PCI");
        for device in intel {
            println!("merged Intel profile:\n{device:#?}");
        }
    }

    #[tokio::test]
    async fn npu_provider_reads_accel_nodes_and_skips_other_accelerators() {
        let root = fake_root("npu");
        let add = |node: &str, uevent: &str| {
            let dir = root.join("sys/class/accel").join(node).join("device");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("uevent"), uevent).unwrap();
        };
        add("accel0", "DRIVER=intel_vpu\nPCI_ID=8086:7D1D\nPCI_SLOT_NAME=0000:00:0b.0\n");
        add("accel1", "DRIVER=amdxdna\n");
        add("accel2", "DRIVER=habanalabs\n");
        fs::create_dir_all(root.join("sys/module/intel_vpu")).unwrap();
        fs::write(root.join("sys/module/intel_vpu/version"), "1.2.3\n").unwrap();

        let result = NpuHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        let summary: Vec<(&str, Vendor, Option<&str>)> = result.devices.iter().map(|d| (d.id.as_str(), d.vendor, d.driver_version.as_deref())).collect();
        assert_eq!(summary, vec![("npu:pci:0000:00:0b.0", Vendor::Intel, Some("1.2.3")), ("npu:accel1", Vendor::Amd, None)]);
        assert!(result.devices.iter().all(|d| d.kind == DeviceKind::Npu && !d.supported_backends.is_empty()));

        let composite = CompositeHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        assert_eq!(composite.devices.iter().filter(|d| d.kind == DeviceKind::Npu).count(), 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn npu_provider_reports_nothing_without_the_accel_class() {
        let root = fake_root("npu-none");
        let result = NpuHardwareProvider::with_root(root.clone()).probe().await.unwrap();
        assert!(result.devices.is_empty() && !result.partial);
        let _ = fs::remove_dir_all(&root);
    }
}
