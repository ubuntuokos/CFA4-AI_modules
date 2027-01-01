//! Resource budgets (ACS-2): how much of the machine CFA4's heavy work may take at most.
//!
//! A budget is computed from the **nominal** resources ([`Nominal`]) and the user's
//! [`BudgetSettings`]: the effective RAM (physical or the cgroup limit) minus a reserve for the
//! desktop and other programs, optionally capped by the user; the effective CPUs minus a reserve;
//! and per GPU its VRAM minus a reserve. The **current** load is not part of the budget: the
//! [`crate::manager::Manager`] checks it at every reservation, so a budget stays stable while the
//! load moves.
//!
//! GPUs (ADR-0008 §3):
//! - a GPU whose VRAM is unknown gets no budget (unknown is never enough);
//! - a GPU that drives a display, or whose display use is unknown, gets no budget unless the user
//!   turned it on; a GPU known to drive no display gets one unless the user turned it off
//!   ([`BudgetSettings::ai_gpus`], CFA4-ADAPTIVE-CAPABILITY-001 §8.3). The manager still prefers
//!   the GPUs that drive no display.

use std::collections::BTreeMap;

use cfa4_route::Vendor;
use serde::{Deserialize, Serialize};

use crate::resources::Nominal;

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

/// The user's settings (serde, so the UI, the control channel and MCP read and set them).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BudgetSettings {
    /// RAM kept free for the desktop and other programs. `None`: the larger of 2 GiB and 10 % of
    /// the effective RAM.
    pub ram_reserve_bytes: Option<u64>,
    /// At most this much RAM for CFA4's heavy work, on top of the reserve. `None`: no cap.
    pub ram_limit_bytes: Option<u64>,
    /// CPU kept free, in thousandths of a CPU (1000 = one CPU).
    pub cpu_reserve_milli: u64,
    /// VRAM kept free on every GPU (driver, compositor, other programs).
    pub vram_reserve_bytes: u64,
    /// The user's per-card switch, keyed by [`GpuNominal::ai_key`] (PCI address and device id):
    /// `true` on, `false` off, no entry: not set.
    pub ai_gpus: BTreeMap<String, bool>,
}

impl Default for BudgetSettings {
    fn default() -> Self {
        BudgetSettings { ram_reserve_bytes: None, ram_limit_bytes: None, cpu_reserve_milli: 1000, vram_reserve_bytes: 512 * MIB, ai_gpus: BTreeMap::new() }
    }
}

/// One GPU's budget.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuBudget {
    pub node: String,
    /// Which runtimes can use it (CUDA: NVIDIA, ROCm: AMD, OpenVINO: Intel).
    #[serde(default)]
    pub vendor: Option<Vendor>,
    pub vram_bytes: u64,
    /// Kept free on the card, also against other programs' current use.
    pub vram_reserve_bytes: u64,
    /// It drives a display, or its display use is unknown: taken only when no other card can.
    #[serde(default)]
    pub display: bool,
}

/// Why a GPU got no budget.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "reason")]
pub enum GpuExcluded {
    VramUnknown {
        node: String,
    },
    DrivesDisplay {
        node: String,
    },
    /// Whether it drives a display could not be read; treated as if it did.
    DisplayUnknown {
        node: String,
    },
    /// The user turned it off.
    TurnedOff {
        node: String,
    },
    TooSmall {
        node: String,
        vram_bytes: u64,
    },
}

/// What CFA4's heavy work may take at most.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Budget {
    /// `None`: the effective RAM is unknown, so no RAM can be promised.
    pub ram_bytes: Option<u64>,
    /// Kept free, also against other programs' current use.
    pub ram_reserve_bytes: u64,
    pub cpu_milli: Option<u64>,
    pub gpus: Vec<GpuBudget>,
    pub excluded: Vec<GpuExcluded>,
    /// Neural processors; each takes one task at a time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub npus: Vec<NpuBudget>,
}

/// One NPU's budget: there is no memory number to split, the processor is held whole.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NpuBudget {
    pub node: String,
    pub vendor: Vendor,
}

impl Budget {
    pub fn new(nominal: &Nominal, settings: &BudgetSettings) -> Self {
        let effective = nominal.ram_effective_bytes();
        let ram_reserve = settings.ram_reserve_bytes.unwrap_or_else(|| effective.map_or(2 * GIB, |e| (e / 10).max(2 * GIB)));
        let ram_bytes = effective.map(|e| {
            let after_reserve = e.saturating_sub(ram_reserve);
            settings.ram_limit_bytes.map_or(after_reserve, |cap| after_reserve.min(cap))
        });
        let cpu_milli = nominal.cpus_effective_milli().map(|c| c.saturating_sub(settings.cpu_reserve_milli));

        let mut excluded = Vec::new();
        let mut gpus = Vec::new();
        for gpu in &nominal.gpus {
            let node = || gpu.node.clone();
            let set = gpu.ai_key().and_then(|k| settings.ai_gpus.get(&k).copied());
            if set == Some(false) {
                excluded.push(GpuExcluded::TurnedOff { node: node() });
                continue;
            }
            let Some(total) = gpu.vram_total_bytes else {
                excluded.push(GpuExcluded::VramUnknown { node: node() });
                continue;
            };
            let vram = total.saturating_sub(settings.vram_reserve_bytes);
            if vram == 0 {
                excluded.push(GpuExcluded::TooSmall { node: node(), vram_bytes: total });
                continue;
            }
            let display = gpu.drives_display != Some(false);
            if display && set != Some(true) {
                excluded.push(if gpu.drives_display.is_none() {
                    GpuExcluded::DisplayUnknown { node: node() }
                } else {
                    GpuExcluded::DrivesDisplay { node: node() }
                });
                continue;
            }
            gpus.push(GpuBudget { node: node(), vendor: Some(gpu.vendor), vram_bytes: vram, vram_reserve_bytes: settings.vram_reserve_bytes, display });
        }
        let npus = nominal.npus.iter().map(|n| NpuBudget { node: n.node.clone(), vendor: n.vendor }).collect();
        Budget { ram_bytes, ram_reserve_bytes: ram_reserve, cpu_milli, gpus, excluded, npus }
    }

    pub fn gpu(&self, node: &str) -> Option<&GpuBudget> {
        self.gpus.iter().find(|g| g.node == node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::GpuNominal;

    fn gpu(node: &str, vram_gib: Option<u64>, display: Option<bool>) -> GpuNominal {
        GpuNominal {
            node: node.into(),
            vendor: Vendor::Nvidia,
            driver: "nvidia".into(),
            vram_total_bytes: vram_gib.map(|g| g * GIB),
            drives_display: display,
            pci: None,
            pci_id: None,
        }
    }

    #[test]
    fn the_reference_machine_under_the_minimum_profile() {
        // 512 GB, 32 CPUs, a 16 GiB scope with 8 CPUs; A1000 8 GB on the display, A4000 16 GB for compute
        let n = Nominal {
            ram_physical_bytes: Some(512 * GIB),
            ram_cgroup_limit_bytes: Some(16 * GIB),
            cpus_online: Some(32),
            cpu_quota_milli: Some(8000),
            gpus: vec![gpu("renderD128", Some(8), Some(true)), gpu("renderD129", Some(16), Some(false))],
            ..Nominal::default()
        };
        let b = Budget::new(&n, &BudgetSettings::default());
        assert_eq!(b.ram_reserve_bytes, 2 * GIB, "10 % of 16 GiB is below the 2 GiB floor");
        assert_eq!(b.ram_bytes, Some(14 * GIB));
        assert_eq!(b.cpu_milli, Some(7000));
        assert_eq!(
            b.gpus,
            vec![GpuBudget {
                node: "renderD129".into(),
                vendor: Some(Vendor::Nvidia),
                vram_bytes: 16 * GIB - 512 * MIB,
                vram_reserve_bytes: 512 * MIB,
                display: false
            }]
        );
        assert_eq!(b.excluded, vec![GpuExcluded::DrivesDisplay { node: "renderD128".into() }]);
    }

    fn card(node: &str, vram_gib: Option<u64>, display: Option<bool>, bus: u8) -> GpuNominal {
        GpuNominal { pci: Some(format!("0000:{bus:02x}:00.0")), pci_id: Some("10de:24b0".into()), ..gpu(node, vram_gib, display) }
    }

    fn switched(entries: &[(&GpuNominal, bool)]) -> BudgetSettings {
        BudgetSettings { ai_gpus: entries.iter().filter_map(|(g, on)| Some((g.ai_key()?, *on))).collect(), ..BudgetSettings::default() }
    }

    fn nodes(b: &Budget) -> Vec<&str> {
        b.gpus.iter().map(|g| g.node.as_str()).collect()
    }

    #[test]
    fn every_cell_of_the_switch_table() {
        let headless = card("renderD128", Some(16), Some(false), 1);
        for display in [Some(true), None] {
            let shown = card("renderD129", Some(12), display, 2);
            let n = Nominal { gpus: vec![headless.clone(), shown.clone()], ..Nominal::default() };
            let why = if display.is_none() {
                GpuExcluded::DisplayUnknown { node: "renderD129".into() }
            } else {
                GpuExcluded::DrivesDisplay { node: "renderD129".into() }
            };
            // not set
            let b = Budget::new(&n, &BudgetSettings::default());
            assert_eq!((nodes(&b), &b.excluded), (vec!["renderD128"], &vec![why]));
            // on: the display card too, although there is a headless one
            let b = Budget::new(&n, &switched(&[(&headless, true), (&shown, true)]));
            assert_eq!(nodes(&b), vec!["renderD128", "renderD129"]);
            assert_eq!(b.gpus.iter().map(|g| g.display).collect::<Vec<_>>(), vec![false, true]);
            // off
            let b = Budget::new(&n, &switched(&[(&headless, false), (&shown, false)]));
            assert!(b.gpus.is_empty());
            assert_eq!(b.excluded, vec![GpuExcluded::TurnedOff { node: "renderD128".into() }, GpuExcluded::TurnedOff { node: "renderD129".into() }]);
        }
    }

    #[test]
    fn the_setting_stays_with_the_card_not_the_slot_or_the_node() {
        let old = card("renderD128", Some(12), Some(true), 7);
        let s = switched(&[(&old, true)]);
        let renamed = GpuNominal { node: "renderD130".into(), ..old.clone() };
        assert_eq!(nodes(&Budget::new(&Nominal { gpus: vec![renamed], ..Nominal::default() }, &s)), vec!["renderD130"]);
        let swapped = GpuNominal { pci_id: Some("10de:2204".into()), ..old.clone() };
        assert!(Budget::new(&Nominal { gpus: vec![swapped], ..Nominal::default() }, &s).gpus.is_empty());
        let unreadable = GpuNominal { pci: None, ..old };
        assert!(Budget::new(&Nominal { gpus: vec![unreadable], ..Nominal::default() }, &s).gpus.is_empty());
    }

    #[test]
    fn unknown_vram_excludes_even_when_turned_on() {
        let c = card("renderD128", None, Some(false), 1);
        let b = Budget::new(&Nominal { gpus: vec![c.clone()], ..Nominal::default() }, &switched(&[(&c, true)]));
        assert_eq!(b.excluded, vec![GpuExcluded::VramUnknown { node: "renderD128".into() }]);
        assert_eq!((b.ram_bytes, b.cpu_milli), (None, None), "unknown RAM and CPUs promise nothing");
    }

    #[test]
    fn user_caps_and_hostile_reserves_saturate() {
        let n = Nominal { ram_physical_bytes: Some(64 * GIB), cpus_online: Some(2), gpus: vec![gpu("renderD128", Some(1), Some(false))], ..Nominal::default() };
        let s = BudgetSettings { ram_reserve_bytes: Some(u64::MAX), cpu_reserve_milli: u64::MAX, vram_reserve_bytes: 2 * GIB, ..BudgetSettings::default() };
        let b = Budget::new(&n, &s);
        assert_eq!((b.ram_bytes, b.cpu_milli), (Some(0), Some(0)));
        assert_eq!(b.excluded, vec![GpuExcluded::TooSmall { node: "renderD128".into(), vram_bytes: GIB }]);
        let capped = Budget::new(&n, &BudgetSettings { ram_limit_bytes: Some(8 * GIB), ..BudgetSettings::default() });
        assert_eq!(capped.ram_bytes, Some(8 * GIB));
    }

    #[test]
    fn settings_are_serde_with_defaults() {
        let s: BudgetSettings = serde_json::from_str(r#"{"aiGpus":{"0000:01:00.0/10de:24b0":true}}"#).unwrap();
        assert_eq!(s.ai_gpus.get("0000:01:00.0/10de:24b0"), Some(&true));
        assert_eq!(s.cpu_reserve_milli, 1000);
    }
}
