//! AHTO resource scheduler (CFA4-AMPERITE-INTEGRATION-001 FINAL 3.4, §2.7,
//! §6.1, §6.2, F4) built on the existing ACS budget, manager and monitor.
//!
//! Every [`ExecutionPlan`] is admitted all at once or not at all. The
//! scheduler delegates RAM, CPU and per-GPU VRAM to [`crate::Manager`] (budget,
//! current load, pressure, dynamic reserves) and keeps the additional frames
//! the plan contract names: pinned RAM, storage I/O, cache policy owner slots,
//! KV-cache policy owner slots and parallel task slots. Unknown limits are
//! never treated as enough (`None` rejects), matching the ACS rule that
//! missing data is never free capacity.
//!
//! - Devices are resolved by stable device id: explicit [`DeviceProfile`]s
//!   (including NVIDIA UUID ids mapped through PCI), `gpu:pci:<pci>` ids and
//!   render nodes from the snapshot. An unknown or absent selected device is
//!   refused, never silently replaced.
//! - Shared system memory is never counted as dedicated VRAM: only devices in
//!   the ACS per-GPU VRAM budget receive VRAM reservations. A device whose
//!   dedicated VRAM is unknown has no budget (existing ACS rule).
//! - Multi-GPU plans reserve VRAM on every selected GPU; if any device fails,
//!   every partial reservation is rolled back before returning the error.
//! - Display protection and per-card AI switches come from the ACS
//!   [`Budget`]: a display-protected GPU is excluded unless the user enabled
//!   it, and the ACS manager prefers headless GPUs.
//! - [`PlanScheduler::observe`] accepts a new resource sample: it updates the
//!   monitor levels, ages the manager's unsettled grants and recomputes the
//!   budget from the new nominal resources. Held reservations stay until
//!   released.
//!
//! The scheduler holds no GPU driver state and never allocates memory itself;
//! a `ResourceReservation` is an admission ticket that the runtime supervisor
//! and backend process honour.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use cfa4_ai_runtime_api::{DeviceKind, DeviceProfile, ExecutionPlan, ResourceReservation, ResourceScheduler, RuntimeError};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::budget::{Budget, BudgetSettings};
use crate::manager::{Class, Denied, GpuRequest, Manager, Request, ReservationId};
use crate::monitor::{Event, Monitor, MonitorConfig};
use crate::resources::Snapshot;

/// Maximum selected devices accepted in one plan (hostile input bound).
pub const MAX_SELECTED_DEVICES: usize = 32;
/// Maximum id/text length accepted from a plan.
const MAX_PLAN_TEXT: usize = 256;
/// Maximum number of live reservations held at once.
pub const MAX_SCHEDULER_RESERVATIONS: usize = 4096;
/// Maximum length of a resource error message.
const MAX_ERROR_TEXT: usize = 2048;

/// Limits for the additional resource frames (plan §2.7). `None` means the
/// limit is unknown; a plan asking for that frame is then refused.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SchedulerLimits {
    /// Total pinned RAM allowed across live reservations (bytes).
    pub pinned_ram_bytes: Option<u64>,
    /// Storage I/O budget across live reservations (bytes/second).
    pub io_bytes_per_sec: Option<u64>,
    /// Maximum live plans that declare a cache policy.
    pub max_cache_policy_owners: Option<u32>,
    /// Maximum live plans that declare a KV-cache policy.
    pub max_kv_cache_policy_owners: Option<u32>,
    /// Maximum live plans (parallel tasks).
    pub max_parallel_tasks: Option<u32>,
}

#[derive(Clone, Debug)]
struct HeldReservation {
    reservation_id: String,
    manager_ids: Vec<ReservationId>,
    gpu_nodes: Vec<String>,
    vram_bytes: u64,
    ram_bytes: u64,
    pinned_ram_bytes: u64,
    io_bytes_per_sec: u64,
    cache_owner: bool,
    kv_cache_owner: bool,
}

#[derive(Debug)]
struct State {
    snapshot: Snapshot,
    settings: BudgetSettings,
    limits: SchedulerLimits,
    monitor: Monitor,
    manager: Manager,
    profiles: Vec<DeviceProfile>,
    device_nodes: BTreeMap<String, String>,
    cpu_devices: BTreeSet<String>,
    held: Vec<HeldReservation>,
    next_reservation: u64,
}

impl State {
    fn rebuild_device_map(&mut self) {
        let mut device_nodes = BTreeMap::new();
        let mut cpu_devices = BTreeSet::new();
        for gpu in &self.snapshot.nominal.gpus {
            device_nodes.insert(gpu.node.clone(), gpu.node.clone());
            if let Some(pci) = &gpu.pci {
                device_nodes.insert(format!("gpu:pci:{}", pci.to_ascii_lowercase()), gpu.node.clone());
            }
        }
        for profile in &self.profiles {
            match profile.kind {
                DeviceKind::Cpu => {
                    cpu_devices.insert(profile.id.clone());
                }
                DeviceKind::Gpu => {
                    if let Some(node) = resolve_profile_node(profile, &self.snapshot) {
                        device_nodes.insert(profile.id.clone(), node);
                    }
                }
                // the scheduler books no NPU: a plan that selects one is refused as unavailable
                DeviceKind::Npu | DeviceKind::Other => {}
            }
        }
        self.device_nodes = device_nodes;
        self.cpu_devices = cpu_devices;
    }

    fn check_limit(&self, name: &str, used: u64, want: u64, limit: Option<u64>) -> Result<(), RuntimeError> {
        let Some(limit) = limit else {
            return Err(RuntimeError::ResourceRejected(format!("{name} limit is unknown")));
        };
        let total = used.checked_add(want).ok_or_else(|| RuntimeError::ResourceRejected(format!("{name} reservation overflow")))?;
        if total > limit {
            return Err(RuntimeError::ResourceRejected(format!("{name} limit exceeded: {total} > {limit}")));
        }
        Ok(())
    }

    fn check_count(&self, name: &str, used: usize, limit: Option<u32>) -> Result<(), RuntimeError> {
        let Some(limit) = limit else {
            return Err(RuntimeError::ResourceRejected(format!("{name} limit is unknown")));
        };
        let want = u64::try_from(used).unwrap_or(u64::MAX).saturating_add(1);
        if want > u64::from(limit) {
            return Err(RuntimeError::ResourceRejected(format!("{name} limit exceeded: {want} > {limit}")));
        }
        Ok(())
    }

    fn used_pinned_ram(&self) -> u64 {
        self.held.iter().fold(0u64, |sum, held| sum.saturating_add(held.pinned_ram_bytes))
    }

    fn used_io(&self) -> u64 {
        self.held.iter().fold(0u64, |sum, held| sum.saturating_add(held.io_bytes_per_sec))
    }

    fn used_cache_owners(&self) -> usize {
        self.held.iter().filter(|held| held.cache_owner).count()
    }

    fn used_kv_cache_owners(&self) -> usize {
        self.held.iter().filter(|held| held.kv_cache_owner).count()
    }

    fn release_manager_ids(&mut self, ids: &[ReservationId]) {
        for id in ids {
            self.manager.release(*id);
        }
    }

    fn reserve(&mut self, plan: &ExecutionPlan) -> Result<ResourceReservation, RuntimeError> {
        let plan_id = plan.plan_id.as_str();
        if self.held.len() >= MAX_SCHEDULER_RESERVATIONS {
            return Err(RuntimeError::ResourceRejected("too many live reservations".into()));
        }

        // Resolve selected devices before touching the ledger. CPU devices are
        // valid without a GPU budget; GPU devices must map to a current GPU.
        let mut gpu_nodes = Vec::new();
        for id in &plan.selected_devices {
            if self.cpu_devices.contains(id) || is_cpu_id(id) {
                continue;
            }
            let Some(node) = self.device_nodes.get(id).cloned() else {
                return Err(RuntimeError::DeviceUnavailable(format!("device {id} is not in the current inventory")));
            };
            gpu_nodes.push(node);
        }

        let ram_bytes = plan.ram_budget_bytes.unwrap_or(0);
        let cpu_threads = plan.cpu_threads.unwrap_or(0);
        let cpu_milli = u64::from(cpu_threads).checked_mul(1000).ok_or_else(|| RuntimeError::ResourceRejected("CPU request overflow".into()))?;
        let pinned_budget = plan.pinned_ram_budget_bytes.unwrap_or(0);
        let pinned_staging = plan.io_storage_strategy.pinned_staging_bytes.unwrap_or(0);
        let pinned_ram_bytes = pinned_budget.checked_add(pinned_staging).ok_or_else(|| RuntimeError::ResourceRejected("pinned RAM request overflow".into()))?;
        let io_bytes_per_sec = plan.estimated_throughput.as_ref().and_then(|throughput| throughput.bytes_per_second).unwrap_or(0);
        let cache_owner = plan.cache_policy.as_ref().is_some_and(|policy| !policy.trim().is_empty());
        let kv_cache_owner = plan.kv_cache_policy.as_ref().is_some_and(|policy| !policy.trim().is_empty());

        let vram_bytes = match (gpu_nodes.is_empty(), plan.vram_budget_bytes) {
            (true, None) => 0u64,
            (true, Some(0)) => 0u64,
            (true, Some(_)) => return Err(RuntimeError::InvalidRequest("plan requests VRAM but selects no GPU".into())),
            (false, None) => {
                return Err(RuntimeError::ResourceRejected("plan selects a GPU but its VRAM budget is unknown".into()));
            }
            (false, Some(vram)) => vram,
        };

        // Additional frames: checked before any Manager mutation.
        self.check_count("parallel task", self.held.len(), self.limits.max_parallel_tasks)?;
        if pinned_ram_bytes > 0 {
            self.check_limit("pinned RAM", self.used_pinned_ram(), pinned_ram_bytes, self.limits.pinned_ram_bytes)?;
        }
        if io_bytes_per_sec > 0 {
            self.check_limit("storage I/O", self.used_io(), io_bytes_per_sec, self.limits.io_bytes_per_sec)?;
        }
        if cache_owner {
            self.check_count("cache policy owner", self.used_cache_owners(), self.limits.max_cache_policy_owners)?;
        }
        if kv_cache_owner {
            self.check_count("KV-cache policy owner", self.used_kv_cache_owners(), self.limits.max_kv_cache_policy_owners)?;
        }

        // Main ACS frames. First check every request against the unchanged
        // ledger and snapshot, then reserve. The lock is held throughout, so a
        // check that passed cannot be invalidated by another reservation; the
        // rollback below still handles hostile id exhaustion.
        let base_request = Request { npu: None, class: Class::Background, ram_bytes, cpu_milli, gpu: None };
        let base_present = ram_bytes > 0 || cpu_milli > 0;
        if base_present {
            self.manager.check(&base_request, &self.snapshot, &self.monitor).map_err(|denied| denied_error(plan_id, denied))?;
        }
        let mut gpu_requests = Vec::with_capacity(gpu_nodes.len());
        for node in &gpu_nodes {
            let request = Request {
                npu: None,
                class: Class::Background,
                ram_bytes: 0,
                cpu_milli: 0,
                gpu: Some(GpuRequest { vram_bytes, node: Some(node.clone()), vendor: None, exclusive: false }),
            };
            self.manager.check(&request, &self.snapshot, &self.monitor).map_err(|denied| denied_error(plan_id, denied))?;
            gpu_requests.push(request);
        }

        let mut manager_ids = Vec::new();
        if base_present {
            match self.manager.try_reserve(&base_request, &self.snapshot, &self.monitor) {
                Ok(grant) => manager_ids.push(grant.id),
                Err(denied) => {
                    self.release_manager_ids(&manager_ids);
                    return Err(denied_error(plan_id, denied));
                }
            }
        }
        for request in &gpu_requests {
            match self.manager.try_reserve(request, &self.snapshot, &self.monitor) {
                Ok(grant) => manager_ids.push(grant.id),
                Err(denied) => {
                    self.release_manager_ids(&manager_ids);
                    return Err(denied_error(plan_id, denied));
                }
            }
        }

        let Some(seq) = self.next_reservation.checked_add(1) else {
            self.release_manager_ids(&manager_ids);
            return Err(RuntimeError::ResourceRejected("reservation ids exhausted".into()));
        };
        let reservation_id = format!("reservation-{}", self.next_reservation);
        if self.held.iter().any(|held| held.reservation_id == reservation_id) {
            self.release_manager_ids(&manager_ids);
            return Err(RuntimeError::ResourceRejected("reservation id collision".into()));
        }
        self.next_reservation = seq;
        let vram_total = vram_bytes
            .checked_mul(u64::try_from(gpu_nodes.len()).map_err(|_| RuntimeError::ResourceRejected("GPU count overflow".into()))?)
            .ok_or_else(|| RuntimeError::ResourceRejected("VRAM reservation overflow".into()))?;
        let reservation = ResourceReservation {
            reservation_id: reservation_id.clone(),
            device_ids: plan.selected_devices.clone(),
            vram_bytes: vram_total,
            ram_bytes,
            pinned_ram_bytes,
            cpu_threads,
        };
        self.held.push(HeldReservation {
            reservation_id,
            manager_ids,
            gpu_nodes,
            vram_bytes: vram_total,
            ram_bytes,
            pinned_ram_bytes,
            io_bytes_per_sec,
            cache_owner,
            kv_cache_owner,
        });
        Ok(reservation)
    }

    fn release(&mut self, reservation_id: &str) -> Result<(), RuntimeError> {
        check_text("reservation id", reservation_id)?;
        let Some(index) = self.held.iter().position(|held| held.reservation_id == reservation_id) else {
            // Releasing an already released or unknown id is a no-op so crash
            // cleanup can be idempotent.
            return Ok(());
        };
        let held = self.held.remove(index);
        self.release_manager_ids(&held.manager_ids);
        Ok(())
    }
}

/// The AHTO resource scheduler backed by the ACS budget, manager and monitor.
/// It is cheap to clone and shares the same ledger between clones.
#[derive(Clone, Debug)]
pub struct PlanScheduler {
    state: Arc<Mutex<State>>,
}

impl PlanScheduler {
    /// Builds a scheduler from a resource snapshot, the user's budget settings,
    /// the additional frame limits and the discovered device profiles.
    pub fn new(snapshot: Snapshot, settings: BudgetSettings, limits: SchedulerLimits, profiles: Vec<DeviceProfile>) -> Self {
        let budget = Budget::new(&snapshot.nominal, &settings);
        let manager = Manager::new(budget);
        let mut monitor = Monitor::new(MonitorConfig::default());
        let _ = monitor.observe(&snapshot);
        let mut state = State {
            snapshot,
            settings,
            limits,
            monitor,
            manager,
            profiles,
            device_nodes: BTreeMap::new(),
            cpu_devices: BTreeSet::new(),
            held: Vec::new(),
            next_reservation: 1,
        };
        state.rebuild_device_map();
        Self { state: Arc::new(Mutex::new(state)) }
    }

    /// Builds a scheduler with unknown additional limits and no profiles; useful
    /// when only the ACS frames are needed. Unknown limits fail closed.
    pub fn from_snapshot(snapshot: Snapshot, settings: BudgetSettings) -> Self {
        Self::new(snapshot, settings, SchedulerLimits::default(), Vec::new())
    }

    /// Feeds a new sample into the dynamic monitor, ages unsettled grants and
    /// recomputes the budget from the new nominal resources. Held reservations
    /// remain until released. Returns the monitor events of the sample.
    pub async fn observe(&self, snapshot: Snapshot) -> Vec<Event> {
        let mut state = self.state.lock().await;
        let events = state.monitor.observe(&snapshot);
        state.manager.observe_sample();
        let budget = Budget::new(&snapshot.nominal, &state.settings);
        state.manager.set_budget(budget);
        state.snapshot = snapshot;
        state.rebuild_device_map();
        events
    }

    /// Number of live reservations.
    pub async fn active_reservations(&self) -> usize {
        self.state.lock().await.held.len()
    }

    /// Snapshot of the additional frame usage, for diagnostics and tests.
    pub async fn frame_usage(&self) -> FrameUsage {
        let state = self.state.lock().await;
        FrameUsage {
            parallel_tasks: state.held.len(),
            pinned_ram_bytes: state.used_pinned_ram(),
            io_bytes_per_sec: state.used_io(),
            cache_policy_owners: state.used_cache_owners(),
            kv_cache_policy_owners: state.used_kv_cache_owners(),
            vram_bytes: state.held.iter().fold(0u64, |sum, held| sum.saturating_add(held.vram_bytes)),
            ram_bytes: state.held.iter().fold(0u64, |sum, held| sum.saturating_add(held.ram_bytes)),
            gpu_nodes: state.held.iter().flat_map(|held| held.gpu_nodes.iter().cloned()).collect(),
        }
    }
}

/// Current usage of the scheduler frames.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrameUsage {
    pub parallel_tasks: usize,
    pub pinned_ram_bytes: u64,
    pub io_bytes_per_sec: u64,
    pub cache_policy_owners: usize,
    pub kv_cache_policy_owners: usize,
    pub vram_bytes: u64,
    pub ram_bytes: u64,
    pub gpu_nodes: Vec<String>,
}

#[async_trait]
impl ResourceScheduler for PlanScheduler {
    async fn reserve(&self, plan: &ExecutionPlan) -> Result<ResourceReservation, RuntimeError> {
        validate_plan(plan)?;
        let mut state = self.state.lock().await;
        state.reserve(plan)
    }

    async fn release(&self, reservation_id: &str) -> Result<(), RuntimeError> {
        let mut state = self.state.lock().await;
        state.release(reservation_id)
    }
}

/// What went wrong while releasing is a hostile id; an unknown id is a no-op.
fn check_text(what: &str, text: &str) -> Result<(), RuntimeError> {
    if text.is_empty() || text.len() > MAX_PLAN_TEXT || text.chars().any(char::is_control) {
        return Err(RuntimeError::InvalidRequest(format!("{what}: empty, too long or contains control characters")));
    }
    Ok(())
}

fn validate_plan(plan: &ExecutionPlan) -> Result<(), RuntimeError> {
    check_text("plan id", &plan.plan_id)?;
    if plan.plan_version == 0 {
        return Err(RuntimeError::InvalidRequest("plan version must be at least 1".into()));
    }
    if plan.schema_version == 0 {
        return Err(RuntimeError::InvalidRequest("plan schema version must be at least 1".into()));
    }
    if plan.selected_devices.len() > MAX_SELECTED_DEVICES {
        return Err(RuntimeError::InvalidRequest(format!("plan selects more than {MAX_SELECTED_DEVICES} devices")));
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for id in &plan.selected_devices {
        check_text("selected device id", id)?;
        if !seen.insert(id.as_str()) {
            return Err(RuntimeError::InvalidRequest(format!("plan selects device {id} more than once")));
        }
    }
    for (name, policy) in [("cache policy", plan.cache_policy.as_deref()), ("KV-cache policy", plan.kv_cache_policy.as_deref())] {
        if let Some(policy) = policy
            && (policy.len() > MAX_PLAN_TEXT || policy.chars().any(char::is_control))
        {
            return Err(RuntimeError::InvalidRequest(format!("{name}: too long or contains control characters")));
        }
    }
    Ok(())
}

fn is_cpu_id(id: &str) -> bool {
    id == "cpu" || id.starts_with("cpu:") || id.starts_with("cpu-")
}

/// Finds the snapshot render node for a device profile. PCI is the stable
/// hardware identifier; UUID-only profiles are mapped to the profile's PCI
/// bus id when discovery supplied it.
fn resolve_profile_node(profile: &DeviceProfile, snapshot: &Snapshot) -> Option<String> {
    let pci_matches = |pci: &str| {
        snapshot.nominal.gpus.iter().find(|gpu| gpu.pci.as_deref().is_some_and(|gpu_pci| gpu_pci.eq_ignore_ascii_case(pci))).map(|gpu| gpu.node.clone())
    };
    if let Some(pci) = profile.topology.pci_bus_id.as_deref()
        && let Some(node) = pci_matches(pci)
    {
        return Some(node);
    }
    if let Some(rest) = profile.id.strip_prefix("gpu:pci:") {
        return pci_matches(rest);
    }
    snapshot.nominal.gpus.iter().find(|gpu| gpu.node == profile.id).map(|gpu| gpu.node.clone())
}

fn clip_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

fn denied_error(plan_id: &str, denied: Denied) -> RuntimeError {
    let detail = match denied {
        Denied::NeverFits { .. } => format!("plan {plan_id} cannot fit: {denied:?}"),
        Denied::Wait { .. } => format!("plan {plan_id} must wait: {denied:?}"),
        Denied::IdsExhausted => format!("plan {plan_id}: reservation ids exhausted"),
    };
    RuntimeError::ResourceRejected(clip_text(&detail, MAX_ERROR_TEXT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cfa4_ai_runtime_api::{
        ComputeCapability, DeviceId, EstimateConfidence, ExecutionMode, GpuArchitecture, IoStorageStrategy, KernelSelection, MemoryModel, MemoryProfile,
        TechnologyStatus, ThroughputEstimate, TopologyProfile, Vendor,
    };
    use cfa4_route::Vendor as RouteVendor;

    use crate::resources::{Current, GpuCurrent, GpuNominal, Nominal};

    const GIB: u64 = 1 << 30;

    fn gpu(node: &str, vram_gib: u64, display: bool, bus: u8) -> GpuNominal {
        GpuNominal {
            node: node.into(),
            vendor: RouteVendor::Nvidia,
            driver: "nvidia".into(),
            vram_total_bytes: Some(vram_gib * GIB),
            drives_display: Some(display),
            pci: Some(format!("0000:{bus:02x}:00.0")),
            pci_id: Some("10de:24b0".into()),
        }
    }

    fn snapshot() -> Snapshot {
        let gpus = vec![gpu("renderD128", 8, true, 1), gpu("renderD129", 16, false, 2), gpu("renderD130", 16, false, 3)];
        Snapshot {
            nominal: Nominal { ram_physical_bytes: Some(32 * GIB), cpus_online: Some(16), gpus: gpus.clone(), ..Nominal::default() },
            current: Current {
                ram_available_bytes: Some(28 * GIB),
                gpus: gpus.iter().map(|g| GpuCurrent { node: g.node.clone(), vram_used_bytes: Some(0), busy_percent: None }).collect(),
                ..Current::default()
            },
            notes: Vec::new(),
        }
    }

    fn profile(id: &str, pci: Option<&str>, uuid: Option<&str>) -> DeviceProfile {
        let mut profile = DeviceProfile::empty(id.into(), DeviceKind::Gpu, Vendor::Nvidia, "Test GPU".into());
        profile.uuid = uuid.map(str::to_string);
        profile.compute = ComputeCapability {
            architecture: GpuArchitecture::NvidiaSm { major: 8, minor: 6 },
            supported_precisions: vec!["fp16".into()],
            tensor_cores: true,
            ray_tracing: true,
        };
        profile.memory = MemoryProfile {
            memory_model: MemoryModel::Dedicated,
            dedicated_vram_total_bytes: Some(16 * GIB),
            dedicated_vram_available_bytes: Some(16 * GIB),
            shared_system_memory_total_bytes: None,
            shared_system_memory_available_bytes: None,
            total_ram_bytes: Some(32 * GIB),
            available_ram_bytes: Some(28 * GIB),
            swap_total_bytes: None,
            swap_free_bytes: None,
            pinned_ram_limit_bytes: Some(4 * GIB),
            storage_read_bytes_per_sec: None,
        };
        profile.topology = TopologyProfile {
            pci_bus_id: pci.map(str::to_string),
            numa_node: Some(0),
            peer_to_peer_supported: Some(false),
            nvlink: false,
            display_attached: false,
            display_attached_known: true,
        };
        profile
    }

    fn limits() -> SchedulerLimits {
        SchedulerLimits {
            pinned_ram_bytes: Some(8 * GIB),
            io_bytes_per_sec: Some(4 * GIB),
            max_cache_policy_owners: Some(2),
            max_kv_cache_policy_owners: Some(2),
            max_parallel_tasks: Some(4),
        }
    }

    fn scheduler_with(profiles: Vec<DeviceProfile>, limits: SchedulerLimits) -> PlanScheduler {
        let settings = BudgetSettings { ai_gpus: BTreeMap::from([("0000:01:00.0/10de:24b0".into(), true)]), ..BudgetSettings::default() };
        PlanScheduler::new(snapshot(), settings, limits, profiles)
    }

    fn scheduler() -> PlanScheduler {
        scheduler_with(vec![], limits())
    }

    fn plan(device: &str, vram_gib: u64) -> ExecutionPlan {
        ExecutionPlan {
            schema_version: 1,
            plan_id: "plan-1".into(),
            plan_version: 1,
            task_id: "task-1".into(),
            task_type: "text_generation".into(),
            model_id: Some("model-a".into()),
            media_asset_ids: Vec::new(),
            backend_id: "amperite".into(),
            backend_version: "0.1".into(),
            backend_build_id: Some("build-1".into()),
            selected_devices: vec![device.into()],
            selected_device_roles: Vec::new(),
            display_protection_applied: false,
            execution_mode: ExecutionMode::SingleDevice,
            kernel_selection: KernelSelection { kernel: "amperite-fp16".into(), precision: "fp16".into(), quantization: None },
            vram_budget_bytes: Some(vram_gib * GIB),
            vram_breakdown: None,
            ram_budget_bytes: Some(4 * GIB),
            pinned_ram_budget_bytes: Some(512 * (1 << 20)),
            cache_policy: Some("lru".into()),
            kv_cache_policy: Some("paged".into()),
            cpu_threads: Some(2),
            io_storage_strategy: IoStorageStrategy { pinned_staging_bytes: Some(256 * (1 << 20)), ..IoStorageStrategy::default() },
            estimated_ttft_ms: None,
            estimated_throughput: Some(ThroughputEstimate {
                tokens_per_second: None,
                frames_per_second: None,
                bytes_per_second: Some(GIB),
                confidence: EstimateConfidence::Unknown,
            }),
            estimated_total_ms: None,
            quality_status: TechnologyStatus::FunctionValidated,
            fallback_plan: None,
            rationale: "test".into(),
            requires_user_approval: false,
        }
    }

    #[tokio::test]
    async fn reserves_all_frames_and_release_frees_them() {
        let scheduler = scheduler();
        let reservation = scheduler.reserve(&plan("renderD129", 8)).await.unwrap();
        assert_eq!(reservation.reservation_id, "reservation-1");
        assert_eq!(reservation.device_ids, vec![DeviceId::from("renderD129")]);
        assert_eq!(reservation.vram_bytes, 8 * GIB);
        assert_eq!(reservation.ram_bytes, 4 * GIB);
        assert_eq!(reservation.pinned_ram_bytes, 512 * (1 << 20) + 256 * (1 << 20), "pinned budget plus pinned staging");
        assert_eq!(reservation.cpu_threads, 2);
        let usage = scheduler.frame_usage().await;
        assert_eq!(usage.parallel_tasks, 1);
        assert_eq!(usage.pinned_ram_bytes, reservation.pinned_ram_bytes);
        assert_eq!(usage.io_bytes_per_sec, GIB);
        assert_eq!(usage.cache_policy_owners, 1);
        assert_eq!(usage.kv_cache_policy_owners, 1);
        assert_eq!(usage.gpu_nodes, vec!["renderD129".to_string()]);
        assert_eq!(usage.vram_bytes, 8 * GIB);

        scheduler.release(&reservation.reservation_id).await.unwrap();
        let usage = scheduler.frame_usage().await;
        assert_eq!(usage, FrameUsage::default());
        assert_eq!(scheduler.reserve(&plan("renderD129", 8)).await.unwrap().reservation_id, "reservation-2");
        // Releasing twice (or an unknown id) is idempotent.
        scheduler.release("reservation-2").await.unwrap();
        scheduler.release("reservation-2").await.unwrap();
        scheduler.release("never-existed").await.unwrap();
    }

    #[tokio::test]
    async fn unknown_or_inconsistent_budgets_and_limits_fail_closed() {
        let scheduler = scheduler();
        let mut bad = plan("renderD129", 8);
        bad.vram_budget_bytes = None;
        assert!(matches!(scheduler.reserve(&bad).await, Err(RuntimeError::ResourceRejected(_))), "unknown VRAM on a GPU plan");
        let mut no_gpu = plan("renderD129", 8);
        no_gpu.selected_devices = vec![DeviceId::from("cpu:0")];
        assert!(matches!(scheduler.reserve(&no_gpu).await, Err(RuntimeError::InvalidRequest(_))), "VRAM requested without a GPU");

        let scheduler = scheduler_with(vec![], SchedulerLimits::default());
        let result = scheduler.reserve(&plan("renderD129", 8)).await;
        assert!(matches!(result, Err(RuntimeError::ResourceRejected(_))), "unknown parallel limit must reject");

        // Unknown pinned RAM limit rejects a plan that asks for pinned RAM.
        let no_pinned = SchedulerLimits { pinned_ram_bytes: None, ..limits() };
        let scheduler = scheduler_with(vec![], no_pinned);
        assert!(matches!(scheduler.reserve(&plan("renderD129", 8)).await, Err(RuntimeError::ResourceRejected(_))));

        // More than the total budget never fits.
        assert!(matches!(scheduler_with(vec![], limits()).reserve(&plan("renderD129", 32)).await, Err(RuntimeError::ResourceRejected(_))));
        let mut huge = plan("renderD129", 8);
        huge.ram_budget_bytes = Some(u64::MAX);
        assert!(matches!(scheduler.reserve(&huge).await, Err(RuntimeError::ResourceRejected(_))));
        assert_eq!(scheduler.active_reservations().await, 0, "no partial registration");
    }

    #[tokio::test]
    async fn unknown_current_memory_and_display_protection_are_honoured() {
        let mut snap = snapshot();
        snap.current.ram_available_bytes = None;
        let scheduler = PlanScheduler::new(
            snap,
            BudgetSettings { ai_gpus: BTreeMap::from([("0000:01:00.0/10de:24b0".into(), true)]), ..BudgetSettings::default() },
            limits(),
            Vec::new(),
        );
        assert!(matches!(scheduler.reserve(&plan("renderD129", 8)).await, Err(RuntimeError::ResourceRejected(_))), "unknown free RAM is never enough");

        // The display card is excluded by default even though it has room.
        let default_settings = PlanScheduler::new(snapshot(), BudgetSettings::default(), limits(), Vec::new());
        assert!(matches!(default_settings.reserve(&plan("renderD128", 4)).await, Err(RuntimeError::ResourceRejected(_))));
        let display_enabled = scheduler_with(vec![], limits());
        assert!(display_enabled.reserve(&plan("renderD128", 4)).await.is_ok(), "enabled display card is usable");
    }

    #[tokio::test]
    async fn multi_gpu_reservation_is_atomic_and_rolls_back_on_failure() {
        let mut both = plan("renderD129", 8);
        both.selected_devices = vec![DeviceId::from("renderD129"), DeviceId::from("renderD130")];
        let scheduler = scheduler();
        let reservation = scheduler.reserve(&both).await.unwrap();
        assert_eq!(reservation.vram_bytes, 16 * GIB);
        assert_eq!(scheduler.frame_usage().await.gpu_nodes, vec!["renderD129", "renderD130"]);
        scheduler.release(&reservation.reservation_id).await.unwrap();

        // One selected card has no room: not even the other card is reserved.
        let mut bad = plan("renderD129", 8);
        bad.selected_devices = vec![DeviceId::from("renderD129"), DeviceId::from("renderD128")];
        bad.vram_budget_bytes = Some(10 * GIB);
        assert!(matches!(scheduler.reserve(&bad).await, Err(RuntimeError::ResourceRejected(_))));
        assert_eq!(scheduler.frame_usage().await, FrameUsage::default());
    }

    #[tokio::test]
    async fn additional_frames_are_enforced_and_released() {
        let scheduler = scheduler_with(vec![], SchedulerLimits { max_cache_policy_owners: Some(1), max_kv_cache_policy_owners: Some(1), ..limits() });
        let first = scheduler.reserve(&plan("renderD129", 4)).await.unwrap();
        assert!(matches!(scheduler.reserve(&plan("renderD130", 4)).await, Err(RuntimeError::ResourceRejected(_))), "second cache owner refused");
        scheduler.release(&first.reservation_id).await.unwrap();
        assert!(scheduler.reserve(&plan("renderD130", 4)).await.is_ok());

        let pinned_limited = scheduler_with(vec![], SchedulerLimits { pinned_ram_bytes: Some(512 * (1 << 20)), ..limits() });
        assert!(matches!(pinned_limited.reserve(&plan("renderD129", 4)).await, Err(RuntimeError::ResourceRejected(_))), "pinned total exceeds limit");
        let io_limited = scheduler_with(vec![], SchedulerLimits { io_bytes_per_sec: Some(GIB / 2), ..limits() });
        assert!(matches!(io_limited.reserve(&plan("renderD129", 4)).await, Err(RuntimeError::ResourceRejected(_))), "I/O total exceeds limit");
        let parallel_limited = scheduler_with(vec![], SchedulerLimits { max_parallel_tasks: Some(1), ..limits() });
        assert!(parallel_limited.reserve(&plan("renderD129", 4)).await.is_ok());
        assert!(matches!(parallel_limited.reserve(&plan("renderD130", 4)).await, Err(RuntimeError::ResourceRejected(_))), "parallel slot limit");
    }

    #[tokio::test]
    async fn device_ids_resolve_from_profiles_uuid_and_pci_and_unknown_devices_are_refused() {
        let profiles = vec![profile("gpu:uuid:aaaa", Some("0000:02:00.0"), Some("aaaa")), profile("gpu:pci:0000:03:00.0", None, None)];
        let scheduler = scheduler_with(profiles, limits());
        let res = scheduler.reserve(&plan("gpu:uuid:aaaa", 4)).await.unwrap();
        assert_eq!(res.device_ids, vec![DeviceId::from("gpu:uuid:aaaa")]);
        assert_eq!(scheduler.frame_usage().await.gpu_nodes, vec!["renderD129"]);
        scheduler.release(&res.reservation_id).await.unwrap();
        let res = scheduler.reserve(&plan("gpu:pci:0000:03:00.0", 4)).await.unwrap();
        assert_eq!(scheduler.frame_usage().await.gpu_nodes, vec!["renderD130"]);
        scheduler.release(&res.reservation_id).await.unwrap();

        assert!(matches!(scheduler.reserve(&plan("gpu:uuid:unknown", 4)).await, Err(RuntimeError::DeviceUnavailable(_))));
        let mut duplicate = plan("renderD129", 4);
        duplicate.selected_devices = vec![DeviceId::from("renderD129"), DeviceId::from("renderD129")];
        assert!(matches!(scheduler.reserve(&duplicate).await, Err(RuntimeError::InvalidRequest(_))));

        // Intel-style shared memory is not a GPU budget with dedicated VRAM.
        let mut shared = snapshot();
        shared.nominal.gpus.push(GpuNominal {
            node: "renderD131".into(),
            vendor: RouteVendor::Intel,
            driver: "i915".into(),
            vram_total_bytes: None,
            drives_display: Some(false),
            pci: Some("0000:04:00.0".into()),
            pci_id: Some("8086:9a49".into()),
        });
        shared.current.gpus.push(GpuCurrent { node: "renderD131".into(), vram_used_bytes: None, busy_percent: None });
        let shared_scheduler = PlanScheduler::new(shared, BudgetSettings::default(), limits(), Vec::new());
        assert!(matches!(shared_scheduler.reserve(&plan("renderD131", 1)).await, Err(RuntimeError::ResourceRejected(_))));
    }

    #[tokio::test]
    async fn dynamic_observation_updates_current_load_and_nominal_budget() {
        let snap = snapshot();
        let scheduler = PlanScheduler::new(snap.clone(), BudgetSettings::default(), limits(), Vec::new());
        assert!(scheduler.reserve(&plan("renderD129", 8)).await.is_ok());

        // A sample where the card is now half full by another process: not enough room for a second 8 GiB.
        let mut busy = snap;
        for gpu in &mut busy.current.gpus {
            if gpu.node == "renderD129" {
                gpu.vram_used_bytes = Some(9 * GIB);
            }
        }
        let _ = scheduler.observe(busy).await;
        assert!(matches!(scheduler.reserve(&plan("renderD129", 8)).await, Err(RuntimeError::ResourceRejected(_))));

        // The card disappeared: a new plan selecting it is refused, not silently remapped.
        let mut gone = snapshot();
        gone.nominal.gpus.retain(|gpu| gpu.node != "renderD129");
        gone.current.gpus.retain(|gpu| gpu.node != "renderD129");
        let _ = scheduler.observe(gone).await;
        assert!(matches!(scheduler.reserve(&plan("renderD129", 1)).await, Err(RuntimeError::DeviceUnavailable(_))));
    }

    #[tokio::test]
    async fn cpu_plan_needs_no_gpu_and_hostile_inputs_are_bounded() {
        let scheduler = scheduler();
        let mut cpu_plan = plan("cpu:0", 0);
        cpu_plan.vram_budget_bytes = None;
        cpu_plan.pinned_ram_budget_bytes = None;
        cpu_plan.io_storage_strategy = IoStorageStrategy::default();
        cpu_plan.estimated_throughput = None;
        cpu_plan.cache_policy = None;
        cpu_plan.kv_cache_policy = None;
        let res = scheduler.reserve(&cpu_plan).await.unwrap();
        assert_eq!(res.vram_bytes, 0);
        scheduler.release(&res.reservation_id).await.unwrap();

        let mut big = plan("renderD129", 4);
        big.selected_devices = (0..=MAX_SELECTED_DEVICES).map(|i| DeviceId::from(format!("gpu:{i}"))).collect();
        assert!(matches!(scheduler.reserve(&big).await, Err(RuntimeError::InvalidRequest(_))));
        let mut empty_id = plan("renderD129", 4);
        empty_id.plan_id.clear();
        assert!(matches!(scheduler.reserve(&empty_id).await, Err(RuntimeError::InvalidRequest(_))));
        let mut zero_version = plan("renderD129", 4);
        zero_version.plan_version = 0;
        assert!(matches!(scheduler.reserve(&zero_version).await, Err(RuntimeError::InvalidRequest(_))));
        let mut huge_policy = plan("renderD129", 4);
        huge_policy.cache_policy = Some("x".repeat(MAX_PLAN_TEXT + 1));
        assert!(matches!(scheduler.reserve(&huge_policy).await, Err(RuntimeError::InvalidRequest(_))));
        assert_eq!(scheduler.active_reservations().await, 0);
    }
}
