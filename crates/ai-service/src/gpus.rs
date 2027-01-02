//! The GPUs the editor allows this service to use (CFA4-VRAMSHARE-001 26.4): PCI addresses on the
//! command line, checked here and turned into NVML UUIDs.

use cfa4_ai_runtime_api::DeviceProfile;
use cfa4_tasks::gpumem::PciAddress;

/// More cards than one machine holds.
const MAX_GPUS: usize = 64;

/// `0000:01:00.0,0000:41:00.0`; an empty text is an empty list.
///
/// # Errors
/// A bad address or more than 64 of them.
pub fn parse_pci_list(text: &str) -> Result<Vec<PciAddress>, String> {
    list(text, |t| PciAddress::parse(t).ok_or_else(|| format!("bad PCI address: {t}")))
}

/// `0,2`; an empty text is an empty list.
///
/// # Errors
/// A bad index or more than 64 of them.
pub fn parse_index_list(text: &str) -> Result<Vec<u32>, String> {
    list(text, |t| t.parse().map_err(|_| format!("bad Vulkan device index: {t}")))
}

fn list<T>(text: &str, one: impl Fn(&str) -> Result<T, String>) -> Result<Vec<T>, String> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    if text.split(',').count() > MAX_GPUS {
        return Err(format!("more than {MAX_GPUS} GPUs listed"));
    }
    text.split(',').map(one).collect()
}

/// Whether the device is one of the listed cards. A device without a PCI address is not.
#[must_use]
pub fn listed(device: &DeviceProfile, allowed: &[PciAddress]) -> bool {
    device.topology.pci_bus_id.as_deref().and_then(PciAddress::parse).is_some_and(|a| allowed.contains(&a))
}

/// The NVML UUIDs of the listed cards. A card without a UUID is left out, never widened to all.
#[must_use]
pub fn uuids(devices: &[DeviceProfile], allowed: &[PciAddress]) -> Vec<String> {
    devices.iter().filter(|d| listed(d, allowed)).filter_map(|d| d.uuid.clone()).collect()
}

#[cfg(test)]
mod tests {
    use cfa4_ai_runtime_api::{DeviceKind, Vendor};

    use super::*;

    fn card(pci: &str, uuid: Option<&str>) -> DeviceProfile {
        let mut d = DeviceProfile::empty(pci.into(), DeviceKind::Gpu, Vendor::Nvidia, "card".into());
        d.topology.pci_bus_id = Some(pci.into());
        d.uuid = uuid.map(str::to_owned);
        d
    }

    #[test]
    fn lists_are_checked_and_bounded() {
        assert_eq!(parse_pci_list("").map(|l| l.len()), Ok(0));
        assert_eq!(parse_pci_list("0000:01:00.0,0000:41:00.0").map(|l| l.len()), Ok(2));
        assert_eq!(parse_index_list("0,2"), Ok(vec![0, 2]));
        assert!(parse_pci_list("0000:01:00.0,").is_err());
        assert!(parse_index_list("-1").is_err());
        assert!(parse_index_list(&vec!["1"; MAX_GPUS + 1].join(",")).is_err());
    }

    #[test]
    fn only_listed_cards_with_a_uuid_are_named() {
        let devices = [card("0000:01:00.0", Some("GPU-a")), card("0000:02:00.0", Some("GPU-b")), card("0000:03:00.0", None)];
        let allowed = parse_pci_list("0000:02:00.0,0000:03:00.0").unwrap_or_default();
        assert_eq!(uuids(&devices, &allowed), ["GPU-b"]);
    }
}
