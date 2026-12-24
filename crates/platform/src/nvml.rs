//! NVIDIA NVML hardware reader (CFA4-AMPERITE-INTEGRATION-001 FINAL 3.3, F1).
//!
//! Loads `libnvidia-ml.so.1` at run time through `libloading` (no NVML headers or
//! SDK at build time, no `unsafe` outside this module) and reads what the driver
//! publishes: name, UUID, PCI bus id, VRAM total/free, temperature, power use, GPU
//! utilization, CUDA compute capability, physical display connection, virtualization mode, MIG
//! mode, the system driver version and the CUDA driver API version.
//!
//! Every field is optional: a failed NVML call leaves that field `None` ("unknown"),
//! never a zero or a made-up default. Without the library [`probe`] returns a typed
//! [`HardwareDiscoveryError::ProviderUnavailable`]; callers treat that as "no NVML
//! reading", not as "no GPU".
//!
//! CFA4 targets Linux x86_64 only (AGENTS.md R5.1): there is no non-Linux branch.

use std::ffi::{c_char, c_void};

use cfa4_ai_runtime_api::{HardwareDiscoveryError, NvmlDevice, NvmlProbe, NvmlVirtualizationMode};

fn provider_error(reason: impl Into<String>) -> HardwareDiscoveryError {
    HardwareDiscoveryError::ProviderUnavailable { provider: "nvml".into(), reason: reason.into() }
}

/// Reads a NUL-terminated C string buffer. Invalid UTF-8 and empty strings are `None`.
fn read_cstr(buf: &[u8]) -> Option<String> {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let text = std::str::from_utf8(&buf[..end]).ok()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

const NVML_SUCCESS: i32 = 0;
const NVML_DEVICE_NAME_BUFFER_SIZE: usize = 96;
const NVML_DEVICE_UUID_BUFFER_SIZE: usize = 96;
const NVML_DRIVER_VERSION_BUFFER_SIZE: usize = 80;
const NVML_TEMPERATURE_GPU: u32 = 0;

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

#[repr(C)]
#[derive(Default)]
struct NvmlPciInfo {
    bus_id_legacy: [u8; 16],
    domain: u32,
    bus: u32,
    device: u32,
    pci_device_id: u32,
    pci_subsystem_id: u32,
    bus_id: [u8; 32],
}

type Init = unsafe extern "C" fn() -> i32;
type Shutdown = unsafe extern "C" fn() -> i32;
type GetCount = unsafe extern "C" fn(*mut u32) -> i32;
type GetHandle = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type GetName = unsafe extern "C" fn(*mut c_void, *mut c_char, u32) -> i32;
type GetUuid = unsafe extern "C" fn(*mut c_void, *mut c_char, u32) -> i32;
type GetMemory = unsafe extern "C" fn(*mut c_void, *mut NvmlMemory) -> i32;
type GetTemperature = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;
type GetPower = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type GetUtilization = unsafe extern "C" fn(*mut c_void, *mut NvmlUtilization) -> i32;
type GetCompute = unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32) -> i32;
type GetPci = unsafe extern "C" fn(*mut c_void, *mut NvmlPciInfo) -> i32;
type GetDriver = unsafe extern "C" fn(*mut c_char, u32) -> i32;
type GetDisplayMode = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type GetVirtualizationMode = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type GetMigMode = unsafe extern "C" fn(*mut c_void, *mut u32, *mut u32) -> i32;
type GetCudaDriverVersion = unsafe extern "C" fn(*mut i32) -> i32;

macro_rules! sym {
    ($lib:expr, $name:literal, $ty:ty) => {
        *$lib.get::<$ty>(concat!($name, "\0").as_bytes()).map_err(|e| provider_error(format!("missing symbol {}: {e}", $name)))?
    };
}

/// The value of a call that succeeded, `None` for any NVML error status.
fn ok<T>(status: i32, value: T) -> Option<T> {
    (status == NVML_SUCCESS).then_some(value)
}

fn read_buf(status: i32, buf: &[u8]) -> Option<String> {
    ok(status, ()).and_then(|()| read_cstr(buf))
}

fn format_pci_bus_id(pci: &NvmlPciInfo) -> Option<String> {
    if pci.bus == 0 && pci.device == 0 {
        return read_cstr(&pci.bus_id);
    }
    Some(format!("{:04x}:{:02x}:{:02x}.0", pci.domain & 0xffff, pci.bus & 0xff, pci.device & 0xff))
}

/// NVML encodes the CUDA driver API version as `1000 * major + 10 * minor`.
fn cuda_version_string(encoded: i32) -> Option<String> {
    if encoded <= 0 {
        return None;
    }
    let major = encoded / 1000;
    let minor = (encoded % 1000) / 10;
    Some(format!("{major}.{minor}"))
}

fn virtualization_mode(mode: u32) -> NvmlVirtualizationMode {
    match mode {
        0 => NvmlVirtualizationMode::None,
        1 => NvmlVirtualizationMode::Passthrough,
        2 => NvmlVirtualizationMode::VirtualGpu,
        3 => NvmlVirtualizationMode::HostVirtualGpu,
        4 => NvmlVirtualizationMode::HostVsga,
        other => NvmlVirtualizationMode::Unknown(other),
    }
}

/// Reads the driver version, CUDA driver API version and every NVIDIA GPU.
///
/// `nvmlInit_v2` / `nvmlShutdown` bracket the probe. A missing library or a failed
/// init is a typed provider error; a single failed device call leaves that field
/// `None` and keeps the rest of the device and the other devices.
pub fn probe() -> Result<NvmlProbe, HardwareDiscoveryError> {
    // SAFETY: NVML C ABI from NVIDIA's public nvml.h. Every pointer passed to the
    // driver points to a live local buffer of the stated size; every status is
    // checked before its buffer is read. The library stays loaded until after
    // nvmlShutdown, and no handle outlives the call. Function signatures match the
    // vendor declarations for the pinned driver/API generation.
    unsafe {
        let library = libloading::Library::new("libnvidia-ml.so.1").map_err(|e| provider_error(format!("no NVIDIA ML library (libnvidia-ml.so.1): {e}")))?;
        let init: Init = sym!(library, "nvmlInit_v2", Init);
        let shutdown: Shutdown = sym!(library, "nvmlShutdown", Shutdown);
        let get_count: GetCount = sym!(library, "nvmlDeviceGetCount_v2", GetCount);
        let get_handle: GetHandle = sym!(library, "nvmlDeviceGetHandleByIndex_v2", GetHandle);
        let get_name: GetName = sym!(library, "nvmlDeviceGetName", GetName);
        let get_uuid: GetUuid = sym!(library, "nvmlDeviceGetUUID", GetUuid);
        let get_memory: GetMemory = sym!(library, "nvmlDeviceGetMemoryInfo", GetMemory);
        let get_temp: GetTemperature = sym!(library, "nvmlDeviceGetTemperature", GetTemperature);
        let get_power: GetPower = sym!(library, "nvmlDeviceGetPowerUsage", GetPower);
        let get_util: GetUtilization = sym!(library, "nvmlDeviceGetUtilizationRates", GetUtilization);
        let get_compute: GetCompute = sym!(library, "nvmlDeviceGetCudaComputeCapability", GetCompute);
        let get_pci: GetPci = sym!(library, "nvmlDeviceGetPciInfo_v2", GetPci);
        let get_driver: GetDriver = sym!(library, "nvmlSystemGetDriverVersion", GetDriver);
        let get_display_mode: GetDisplayMode = sym!(library, "nvmlDeviceGetDisplayMode", GetDisplayMode);
        let get_virtualization: GetVirtualizationMode = sym!(library, "nvmlDeviceGetVirtualizationMode", GetVirtualizationMode);
        let get_mig_mode: GetMigMode = sym!(library, "nvmlDeviceGetMigMode", GetMigMode);
        let get_cuda_version: GetCudaDriverVersion = sym!(library, "nvmlSystemGetCudaDriverVersion_v2", GetCudaDriverVersion);

        if init() != NVML_SUCCESS {
            return Err(provider_error("nvmlInit failed"));
        }

        let mut driver_buf = [0u8; NVML_DRIVER_VERSION_BUFFER_SIZE];
        let driver_version = read_buf(get_driver(driver_buf.as_mut_ptr().cast(), driver_buf.len() as u32), &driver_buf);

        let mut encoded_cuda = 0i32;
        let cuda_version = ok(get_cuda_version(&mut encoded_cuda), encoded_cuda).and_then(cuda_version_string);

        let mut count = 0u32;
        if get_count(&mut count) != NVML_SUCCESS {
            let _ = shutdown();
            return Err(provider_error("nvmlDeviceGetCount failed"));
        }

        let mut devices = Vec::new();
        for index in 0..count {
            let mut handle: *mut c_void = std::ptr::null_mut();
            if get_handle(index, &mut handle) != NVML_SUCCESS || handle.is_null() {
                continue;
            }

            let mut name_buf = [0u8; NVML_DEVICE_NAME_BUFFER_SIZE];
            let name = read_buf(get_name(handle, name_buf.as_mut_ptr().cast(), name_buf.len() as u32), &name_buf).unwrap_or_default();

            let mut uuid_buf = [0u8; NVML_DEVICE_UUID_BUFFER_SIZE];
            let uuid = read_buf(get_uuid(handle, uuid_buf.as_mut_ptr().cast(), uuid_buf.len() as u32), &uuid_buf);

            let mut mem = NvmlMemory { total: 0, free: 0, used: 0 };
            let (vram_total_bytes, available_vram_bytes) = match ok(get_memory(handle, &mut mem), (mem.total, mem.free)) {
                Some((total, free)) => (Some(total), Some(free)),
                None => (None, None),
            };

            let mut temp = 0u32;
            let temperature_celsius = ok(get_temp(handle, NVML_TEMPERATURE_GPU, &mut temp), temp).and_then(|v| i32::try_from(v).ok());

            let mut milliwatts = 0u32;
            let power_watts = ok(get_power(handle, &mut milliwatts), milliwatts).map(|v| v / 1000);

            let mut util = NvmlUtilization { gpu: 0, memory: 0 };
            let utilization_percent = ok(get_util(handle, &mut util), util.gpu).and_then(|v| u8::try_from(v).ok()).filter(|v| *v <= 100);

            let (mut major, mut minor) = (0i32, 0i32);
            let compute_capability = ok(get_compute(handle, &mut major, &mut minor), ()).and_then(|()| u8::try_from(major).ok().zip(u8::try_from(minor).ok()));

            let mut pci = NvmlPciInfo::default();
            let pci_bus_id = ok(get_pci(handle, &mut pci), ()).and_then(|()| format_pci_bus_id(&pci));

            let mut display = 0u32;
            let display_attached = ok(get_display_mode(handle, &mut display), display != 0);

            let mut virtual_mode = 0u32;
            let virtualization_mode = ok(get_virtualization(handle, &mut virtual_mode), virtualization_mode(virtual_mode));

            let (mut mig_current, mut mig_pending) = (0u32, 0u32);
            let mig_enabled = ok(get_mig_mode(handle, &mut mig_current, &mut mig_pending), mig_current == 1);

            devices.push(NvmlDevice {
                index,
                name,
                uuid,
                pci_bus_id,
                vram_total_bytes,
                available_vram_bytes,
                temperature_celsius,
                power_watts,
                utilization_percent,
                compute_capability,
                display_attached,
                virtualization_mode,
                mig_enabled,
            });
        }

        let _ = shutdown();
        Ok(NvmlProbe { driver_version, cuda_version, devices })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_strings_stop_at_the_nul_and_reject_empty() {
        assert_eq!(read_cstr(b"RTX A4000\0junk"), Some("RTX A4000".into()));
        assert_eq!(read_cstr(b"  padded\t\0"), Some("padded".into()));
        assert_eq!(read_cstr(b"\0"), None);
        assert_eq!(read_cstr(b""), None);
        assert_eq!(read_cstr(&[0xff, 0]), None);
    }

    #[test]
    fn cuda_version_encoding() {
        assert_eq!(cuda_version_string(13040), Some("13.4".into()));
        assert_eq!(cuda_version_string(12040), Some("12.4".into()));
        assert_eq!(cuda_version_string(0), None);
        assert_eq!(cuda_version_string(-1), None);
    }

    #[test]
    fn virtualization_modes_map_to_typed_values() {
        assert_eq!(virtualization_mode(0), NvmlVirtualizationMode::None);
        assert_eq!(virtualization_mode(1), NvmlVirtualizationMode::Passthrough);
        assert_eq!(virtualization_mode(2), NvmlVirtualizationMode::VirtualGpu);
        assert_eq!(virtualization_mode(3), NvmlVirtualizationMode::HostVirtualGpu);
        assert_eq!(virtualization_mode(4), NvmlVirtualizationMode::HostVsga);
        assert_eq!(virtualization_mode(99), NvmlVirtualizationMode::Unknown(99));
    }

    #[test]
    fn probe_never_panics_on_this_machine() {
        // With or without an NVIDIA driver: the library is either absent (typed error) or answers.
        if let Ok(report) = probe() {
            for device in report.devices {
                assert!(device.name.len() <= 96);
            }
        }
    }
}
