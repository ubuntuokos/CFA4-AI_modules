//! `/v1/hardware` (CFA4-AMPERITE-INTEGRATION-001 SZ1, D19): the AHTO device profiles of this
//! computer. The editor owns the per-card "usable for AI tasks" switch and sends it with the
//! request; the service stores nothing.

use std::{collections::BTreeMap, sync::Arc};

use cfa4_ai_runtime_api::{GpuRole, HardwareProbeResult, HardwareProvider, RoleSource};
use cfa4_tasks::{CompositeHardwareProvider, gpumem::PciAddress};
use serde::Deserialize;

/// The most cards one request may name (the editor stores no more).
pub const MAX_CARDS: usize = 64;

/// The sysfs, CPU, ROCm and Intel providers of `cfa4-tasks` with the NVML probe of
/// `cfa4-platform`: the one production place where the two meet.
#[must_use]
pub fn system_provider() -> Arc<dyn HardwareProvider> {
    Arc::new(CompositeHardwareProvider::with_nvml_probe("/".into(), cfa4_platform::nvml::probe))
}

/// The body of `POST /v1/hardware`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardSwitches {
    /// By PCI address, or the editor's `<PCI address>/<vendor:device>` card key:
    /// `true` allows AI work (`Compute`), `false` forbids it (`Excluded`), no entry is `Auto`.
    pub cards: BTreeMap<String, bool>,
}

/// Sets the role of every named card that is present. A malformed key is an error, so that a
/// switched-off card is never silently left usable.
pub fn apply_switches(report: &mut HardwareProbeResult, switches: &CardSwitches) -> Result<(), String> {
    if switches.cards.len() > MAX_CARDS {
        return Err(format!("at most {MAX_CARDS} cards"));
    }
    for (key, on) in &switches.cards {
        let pci = key.split_once('/').map_or(key.as_str(), |(pci, _)| pci);
        let pci = PciAddress::parse(pci).ok_or_else(|| format!("`{key}` is not a PCI address"))?;
        for device in &mut report.devices {
            if device.topology.pci_bus_id.as_deref().and_then(PciAddress::parse) == Some(pci) {
                device.role = if *on { GpuRole::Compute } else { GpuRole::Excluded };
                device.role_source = RoleSource::UserSetting;
            }
        }
    }
    Ok(())
}
