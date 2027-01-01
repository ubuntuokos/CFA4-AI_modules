//! Vendor runtime probes as registry rows (CFA4-MODEL-RUNTIME-MANAGER-001 2.3, MR-16).
//!
//! The hardware discovery (AHTO F1) already reads, per device, the driver and the vendor
//! runtime version. This module turns that into rows of the technology registry (MR-23): one
//! manifest per vendor runtime version and one `Discovered` / `L0Metadata` evidence record per
//! device it was seen on. Nothing here validates anything: a discovered runtime is a
//! [`ComponentRole::Library`] with no build, no licence claim and no approval, so it can never be
//! selected to run a task. A value the probe did not report stays empty: no version is guessed,
//! and a vendor without a device on the machine produces no row (an NVIDIA-only machine gets no
//! ROCm row).

use crate::{
    BackendKind, ComponentRole, DeviceKind, DeviceProfile, DriverAccessMode, GpuArchitecture, IntegrationMode, MaintenanceStatus, SecurityStatus,
    TechnologyDescriptor, TechnologyManifest, TechnologyStatus, ValidationEvidence, ValidationLevel, Vendor,
};

/// One discovered vendor runtime version: its manifest and the evidence per device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredRuntime {
    pub manifest: TechnologyManifest,
    pub evidence: Vec<ValidationEvidence>,
}

struct VendorRuntime {
    id: &'static str,
    name: &'static str,
    backend: BackendKind,
    project_url: &'static str,
}

fn vendor_runtime(vendor: Vendor) -> Option<VendorRuntime> {
    match vendor {
        Vendor::Nvidia => Some(VendorRuntime {
            id: "cuda-runtime",
            name: "NVIDIA CUDA runtime",
            backend: BackendKind::Cuda,
            project_url: "https://developer.nvidia.com/cuda-toolkit",
        }),
        Vendor::Amd => {
            Some(VendorRuntime { id: "rocm-runtime", name: "AMD ROCm runtime", backend: BackendKind::Rocm, project_url: "https://rocm.docs.amd.com/" })
        }
        Vendor::Intel => Some(VendorRuntime {
            id: "level-zero-runtime",
            name: "Intel Level Zero runtime",
            backend: BackendKind::Other { name: "level_zero".into() },
            project_url: "https://github.com/oneapi-src/level-zero",
        }),
        Vendor::Unknown => None,
    }
}

/// The vendor runtimes the probe found, grouped by vendor runtime version. Only available GPUs with a
/// known, non-empty runtime version count; the order is that of the devices.
pub fn discovered_runtimes(devices: &[DeviceProfile]) -> Vec<DiscoveredRuntime> {
    let mut out: Vec<DiscoveredRuntime> = Vec::new();
    for device in devices {
        if device.kind != DeviceKind::Gpu || !device.is_available || device.id.is_empty() {
            continue;
        }
        let Some(runtime) = vendor_runtime(device.vendor) else { continue };
        let Some(version) = device.runtime_version.as_deref().map(str::trim).filter(|v| !v.is_empty()) else { continue };
        let evidence = ValidationEvidence {
            technology_id: runtime.id.into(),
            technology_version: version.into(),
            build_id: None,
            device_id: Some(device.id.clone()),
            driver_version: device.driver_version.clone(),
            runtime_version: Some(version.into()),
            model_id: None,
            quantization: None,
            level: ValidationLevel::L0Metadata,
            status: TechnologyStatus::Discovered,
            verified_at_ms: None,
            notes: vec!["discovered by the hardware probe; not validated".into()],
        };
        if let Some(found) = out.iter_mut().find(|r| r.manifest.descriptor.id == runtime.id && r.manifest.descriptor.version == version) {
            let d = &mut found.manifest.descriptor;
            if device.compute.architecture != GpuArchitecture::Unknown && !d.supported_architectures.contains(&device.compute.architecture) {
                d.supported_architectures.push(device.compute.architecture.clone());
            }
            if device.driver_access_mode != DriverAccessMode::Unknown && !d.supported_driver_access_modes.contains(&device.driver_access_mode) {
                d.supported_driver_access_modes.push(device.driver_access_mode);
            }
            if !found.evidence.iter().any(|e| e.device_id == evidence.device_id && e.driver_version == evidence.driver_version) {
                found.evidence.push(evidence);
            }
            continue;
        }
        let descriptor = TechnologyDescriptor {
            id: runtime.id.into(),
            name: runtime.name.into(),
            version: version.into(),
            build_id: None,
            backend: runtime.backend,
            role: ComponentRole::Library,
            supported_architectures: if device.compute.architecture == GpuArchitecture::Unknown {
                Vec::new()
            } else {
                vec![device.compute.architecture.clone()]
            },
            supported_model_formats: Vec::new(),
            supported_quantizations: Vec::new(),
            supported_tasks: Vec::new(),
            supported_features: Vec::new(),
            supported_precisions: Vec::new(),
            min_driver_version: None,
            min_runtime_version: None,
            supported_driver_access_modes: if device.driver_access_mode == DriverAccessMode::Unknown { Vec::new() } else { vec![device.driver_access_mode] },
            license: None,
            blocker: None,
            known_limitations: vec!["found on this machine by the probe; not validated, never selected automatically".into()],
            validation_evidence: Vec::new(),
        };
        out.push(DiscoveredRuntime {
            manifest: TechnologyManifest {
                descriptor,
                project_url: runtime.project_url.into(),
                attribution: "Vendor component installed on this machine; CFA4 does not distribute it".into(),
                source_commit: None,
                source_tag: None,
                dependencies: Vec::new(),
                integration_mode: IntegrationMode::Adapter,
                security_status: SecurityStatus::Unknown,
                maintenance_status: MaintenanceStatus::Unknown,
            },
            evidence: vec![evidence],
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(id: &str, vendor: Vendor, arch: GpuArchitecture, driver: Option<&str>, runtime: Option<&str>) -> DeviceProfile {
        let mut d = DeviceProfile::empty(id.into(), DeviceKind::Gpu, vendor, "test".into());
        d.compute.architecture = arch;
        d.driver_version = driver.map(str::to_owned);
        d.runtime_version = runtime.map(str::to_owned);
        d
    }

    #[test]
    fn each_vendor_gets_its_own_runtime_row_and_unknown_versions_none() {
        let devices = [
            gpu("gpu:nvidia:0", Vendor::Nvidia, GpuArchitecture::NvidiaSm { major: 8, minor: 6 }, Some("580.65"), Some("13.0")),
            gpu("gpu:amd:0", Vendor::Amd, GpuArchitecture::AmdGcn { family: "gfx1100".into() }, Some("6.8"), Some("7.1")),
            gpu("gpu:intel:0", Vendor::Intel, GpuArchitecture::IntelXe { generation: "xe".into() }, None, Some("1.17")),
            gpu("gpu:nvidia:1", Vendor::Nvidia, GpuArchitecture::NvidiaSm { major: 8, minor: 6 }, Some("580.65"), None),
        ];
        let found = discovered_runtimes(&devices);
        let ids: Vec<_> = found.iter().map(|r| r.manifest.descriptor.id.as_str()).collect();
        assert_eq!(ids, ["cuda-runtime", "rocm-runtime", "level-zero-runtime"]);
        for runtime in &found {
            assert_eq!(runtime.manifest.descriptor.role, ComponentRole::Library);
            assert!(runtime.manifest.descriptor.license.is_none() && runtime.manifest.descriptor.blocker.is_none());
            assert_eq!(runtime.evidence.len(), 1);
            assert_eq!(runtime.evidence[0].status, TechnologyStatus::Discovered);
            assert_eq!(runtime.evidence[0].level, ValidationLevel::L0Metadata);
            assert!(runtime.evidence[0].model_id.is_none() && runtime.evidence[0].build_id.is_none());
        }
        assert_eq!(found[2].evidence[0].driver_version, None, "an unreported driver stays empty");
    }

    #[test]
    fn an_nvidia_only_machine_has_no_rocm_or_intel_row() {
        let devices = [gpu("gpu:nvidia:0", Vendor::Nvidia, GpuArchitecture::NvidiaSm { major: 8, minor: 6 }, Some("580.65"), Some("13.0"))];
        let found = discovered_runtimes(&devices);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].manifest.descriptor.backend, BackendKind::Cuda);
    }

    #[test]
    fn two_cards_of_one_runtime_version_share_one_manifest_and_keep_one_evidence_each() {
        let mut second = gpu("gpu:nvidia:1", Vendor::Nvidia, GpuArchitecture::NvidiaSm { major: 7, minor: 5 }, Some("580.65"), Some("13.0"));
        second.driver_access_mode = DriverAccessMode::Native;
        let devices = [gpu("gpu:nvidia:0", Vendor::Nvidia, GpuArchitecture::NvidiaSm { major: 8, minor: 6 }, Some("580.65"), Some("13.0")), second];
        let found = discovered_runtimes(&devices);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].manifest.descriptor.supported_architectures.len(), 2);
        assert_eq!(found[0].evidence.len(), 2);
        assert_eq!(found[0].manifest.descriptor.supported_driver_access_modes, vec![DriverAccessMode::Native]);
    }

    #[test]
    fn cpu_unavailable_unknown_vendor_and_empty_ids_produce_nothing() {
        let mut cpu = DeviceProfile::empty("cpu:0".into(), DeviceKind::Cpu, Vendor::Unknown, "cpu".into());
        cpu.runtime_version = Some("1".into());
        let mut gone = gpu("gpu:nvidia:0", Vendor::Nvidia, GpuArchitecture::Unknown, None, Some("13.0"));
        gone.is_available = false;
        let unknown = gpu("gpu:x:0", Vendor::Unknown, GpuArchitecture::Unknown, None, Some("1"));
        let blank = gpu("gpu:nvidia:2", Vendor::Nvidia, GpuArchitecture::Unknown, None, Some("  "));
        assert!(discovered_runtimes(&[cpu, gone, unknown, blank]).is_empty());
    }
}
