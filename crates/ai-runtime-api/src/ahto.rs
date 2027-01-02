//! AHTO (Adaptive Hardware & Technology Orchestration) core data model and
//! provider traits (CFA4-AMPERITE-INTEGRATION-001 FINAL 3.3, §6).
//!
//! These extend the existing runtime contract (`ModelRegistry`,
//! `InferenceRuntime`, `RuntimeProviderFactory`); they do not replace it.
//! No upstream engine type, no network, no download. All fields that may be
//! unavailable are `Option`/`unknown`-style rather than fabricated defaults
//! (plan §6.2: missing data is `unknown`, never a guessed value).

use std::collections::BTreeMap;
use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{BackendKind, DeviceId, EstimateConfidence, InferenceTask, ModelId};

/// Hardware vendor (plan §2.2, §3.2–§3.3). Vendor is informational: support
/// decisions are capability and validation-evidence based (§13.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Unknown,
}

/// Broad device kind, so CPU fallback devices are not mistaken for GPUs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceKind {
    Cpu,
    Gpu,
    /// A neural processor; never a GPU and never a CPU fallback.
    Npu,
    Other,
}

/// GPU architecture family. `NvidiaSm { major, minor }` carries the compute
/// capability (e.g. Ampere SM86 -> major 8, minor 6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GpuArchitecture {
    Unknown,
    NvidiaSm { major: u8, minor: u8 },
    AmdGcn { family: String },
    IntelXe { generation: String },
    Other { name: String },
}

/// Normalized compute capability (plan §6.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputeCapability {
    pub architecture: GpuArchitecture,
    /// Precision tags the hardware/backend actually supports, e.g.
    /// "fp32", "fp16", "bf16", "int8", "fp8", "fp4". Empty means unknown,
    /// never "unsupported".
    pub supported_precisions: Vec<String>,
    pub tensor_cores: bool,
    pub ray_tracing: bool,
}

/// How a GPU is accessed by CFA4 (D4: per-GPU native vs virtual driver).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DriverAccessMode {
    /// Native driver directly owns the device.
    Native,
    /// The device is reached through a virtual/vGPU, SR-IOV virtual function or
    /// passthrough/VFIO access, and needs separate validation (plan §4.3).
    Virtual,
    /// Discovery could not establish the access mode.
    Unknown,
}

/// Whether the device has dedicated VRAM, shared system memory, or both.
/// Shared system memory is never reported or counted as dedicated VRAM (§14.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryModel {
    Dedicated,
    SharedSystem,
    Hybrid,
    Unknown,
}

/// Memory profile for a device (plan §6.2). `None` means "unknown", never a
/// fabricated default. Dedicated VRAM and shared system memory are kept apart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryProfile {
    pub memory_model: MemoryModel,
    pub dedicated_vram_total_bytes: Option<u64>,
    pub dedicated_vram_available_bytes: Option<u64>,
    pub shared_system_memory_total_bytes: Option<u64>,
    pub shared_system_memory_available_bytes: Option<u64>,
    pub total_ram_bytes: Option<u64>,
    pub available_ram_bytes: Option<u64>,
    pub swap_total_bytes: Option<u64>,
    pub swap_free_bytes: Option<u64>,
    /// Locked/pinned memory limit (`RLIMIT_MEMLOCK`); `None` means unknown or unlimited.
    pub pinned_ram_limit_bytes: Option<u64>,
    pub storage_read_bytes_per_sec: Option<u64>,
}

impl MemoryProfile {
    pub fn empty() -> Self {
        Self {
            memory_model: MemoryModel::Unknown,
            dedicated_vram_total_bytes: None,
            dedicated_vram_available_bytes: None,
            shared_system_memory_total_bytes: None,
            shared_system_memory_available_bytes: None,
            total_ram_bytes: None,
            available_ram_bytes: None,
            swap_total_bytes: None,
            swap_free_bytes: None,
            pinned_ram_limit_bytes: None,
            storage_read_bytes_per_sec: None,
        }
    }

    /// Dedicated VRAM only. Shared system memory is deliberately not included.
    pub fn has_dedicated_vram(&self) -> bool {
        self.dedicated_vram_total_bytes.is_some()
    }
}

/// CPU and system profile fields (plan §2.2 CPU- és rendszerprofil). The CPU
/// device profile carries this; GPU profiles leave it `None`. Each value is
/// `None` when the system does not publish it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuProfile {
    pub physical_cores: Option<u32>,
    pub logical_threads: Option<u32>,
    /// Instruction sets the CPU reports, e.g. "avx2", "avx512f".
    pub instruction_sets: Vec<String>,
    pub numa_nodes: Option<u32>,
    /// CPU affinity mask in the kernel's list form, e.g. "0-15".
    pub affinity_cpus: Option<String>,
}

/// Topology profile (plan §2.2, §4.3). P2P is `Option` because it must be
/// measured, not inferred from vendor or PCIe link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopologyProfile {
    pub pci_bus_id: Option<String>,
    pub numa_node: Option<u32>,
    pub peer_to_peer_supported: Option<bool>,
    pub nvlink: bool,
    /// Whether a display is attached (runtime fact). The effective GPU role
    /// combines this with the saved role assignment (§13.1, §14.7).
    pub display_attached: bool,
    /// Whether `display_attached` is a known runtime fact. `false` keeps an
    /// unknown value from being read as "no display attached".
    pub display_attached_known: bool,
}

impl TopologyProfile {
    pub fn empty() -> Self {
        Self { pci_bus_id: None, numa_node: None, peer_to_peer_supported: None, nvlink: false, display_attached: false, display_attached_known: false }
    }
}

/// GPU role (D13, §14.7). `Auto` is resolved from `display_attached` and the
/// device kind; `Excluded` means the device must not be selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GpuRole {
    Display,
    Compute,
    Render,
    Excluded,
    Auto,
}

/// Where a role came from: a saved user setting or a runtime fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoleSource {
    UserSetting,
    DisplayAttached,
    Default,
}

/// One saved or per-task role assignment (plan §14.7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRoleAssignment {
    pub device_id: DeviceId,
    pub role: GpuRole,
}

/// Resolve a role against the device kind and its actual display attachment.
/// Unknown display attachment leaves `Auto` unresolved rather than guessing.
pub fn resolve_gpu_role(kind: DeviceKind, display_attached: bool, display_attached_known: bool, role: GpuRole) -> GpuRole {
    match role {
        GpuRole::Auto if kind == DeviceKind::Gpu => {
            if display_attached {
                GpuRole::Display
            } else if display_attached_known {
                GpuRole::Compute
            } else {
                GpuRole::Auto
            }
        }
        GpuRole::Auto if kind == DeviceKind::Cpu => GpuRole::Auto,
        other => other,
    }
}

/// Validation level (plan §11.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ValidationLevel {
    L0Metadata,
    L1Build,
    L2DeviceSmoke,
    L3Functional,
    L4Quality,
    L5Performance,
    L6Stability,
}

impl ValidationLevel {
    pub fn rank(self) -> u8 {
        match self {
            Self::L0Metadata => 0,
            Self::L1Build => 1,
            Self::L2DeviceSmoke => 2,
            Self::L3Functional => 3,
            Self::L4Quality => 4,
            Self::L5Performance => 5,
            Self::L6Stability => 6,
        }
    }

    pub fn at_least(self, required: Self) -> bool {
        self.rank() >= required.rank()
    }
}

/// Technology lifecycle status chain (plan §2.4, §7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TechnologyStatus {
    Discovered,
    LicenseReviewed,
    SourceReviewed,
    BuildValidated,
    DeviceValidated,
    FunctionValidated,
    QualityValidated,
    PerformanceValidated,
    StabilityValidated,
    ApprovedForAutoSelection,
    Blocked,
}

impl TechnologyStatus {
    pub fn rank(self) -> u8 {
        match self {
            Self::Discovered => 0,
            Self::LicenseReviewed => 1,
            Self::SourceReviewed => 2,
            Self::BuildValidated => 3,
            Self::DeviceValidated => 4,
            Self::FunctionValidated => 5,
            Self::QualityValidated => 6,
            Self::PerformanceValidated => 7,
            Self::StabilityValidated => 8,
            Self::ApprovedForAutoSelection => 9,
            Self::Blocked => 0,
        }
    }

    pub fn is_blocked(self) -> bool {
        matches!(self, Self::Blocked)
    }

    /// Device or later validation evidence (not merely metadata/build).
    pub fn proves_device_validation(self) -> bool {
        !self.is_blocked() && self.rank() >= Self::DeviceValidated.rank()
    }
}

/// Validation evidence for one concrete combination (plan §7.2, §11.1,
/// §20.8.3). It is tied to the technology version/build, device, driver,
/// runtime and optional model, so a build success is never functional support.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationEvidence {
    pub technology_id: String,
    pub technology_version: String,
    pub build_id: Option<String>,
    pub device_id: Option<DeviceId>,
    pub driver_version: Option<String>,
    pub runtime_version: Option<String>,
    pub model_id: Option<ModelId>,
    pub quantization: Option<String>,
    pub level: ValidationLevel,
    pub status: TechnologyStatus,
    pub verified_at_ms: Option<u64>,
    pub notes: Vec<String>,
}

/// The exact dimensions a compatibility evaluation asks evidence to match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationContext {
    pub technology_id: String,
    pub technology_version: String,
    pub build_id: Option<String>,
    pub device_id: Option<String>,
    pub driver_version: Option<String>,
    pub runtime_version: Option<String>,
    pub model_id: Option<String>,
    /// Quantization scheme of the model artifact, e.g. "q4_k_m"; `None` for an
    /// unquantized model.
    pub quantization: Option<String>,
}

fn same_optional(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a == b,
        (None, None) => true,
        _ => false,
    }
}

impl ValidationEvidence {
    /// Strict match: every dimension known to the evaluator must agree, and
    /// evidence for a specific build/device/driver/runtime/model/quantization
    /// cannot be borrowed by a different one. `None` on both sides means "not
    /// specific" (for quantization: unquantized).
    pub fn matches(&self, context: &ValidationContext) -> bool {
        self.technology_id == context.technology_id
            && self.technology_version == context.technology_version
            && same_optional(&self.build_id, &context.build_id)
            && same_optional(&self.device_id, &context.device_id)
            && same_optional(&self.driver_version, &context.driver_version)
            && same_optional(&self.runtime_version, &context.runtime_version)
            && same_optional(&self.model_id, &context.model_id)
            && same_optional(&self.quantization, &context.quantization)
    }
}

/// Normalized device profile (plan §1.4, §6.2). The existing
/// `DeviceDescriptor` is a narrow projection of this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceProfile {
    pub id: DeviceId,
    pub kind: DeviceKind,
    pub vendor: Vendor,
    pub model: String,
    pub uuid: Option<String>,
    pub compute: ComputeCapability,
    pub memory: MemoryProfile,
    pub topology: TopologyProfile,
    pub cpu: Option<CpuProfile>,
    pub driver_name: Option<String>,
    pub driver_version: Option<String>,
    pub driver_access_mode: DriverAccessMode,
    pub runtime_version: Option<String>,
    pub mig_enabled: Option<bool>,
    /// Backends the hardware can offer. Empty means unknown, not "none".
    pub supported_backends: Vec<BackendKind>,
    /// Saved role (defaults to `Auto`); see [`Self::effective_role`].
    pub role: GpuRole,
    pub role_source: RoleSource,
    /// Device-specific validation evidence linked to this card/build/driver.
    pub validation_evidence: Vec<ValidationEvidence>,
    pub is_available: bool,
    pub temperature_celsius: Option<i32>,
    pub power_watts: Option<u32>,
    pub utilization_percent: Option<u8>,
}

impl DeviceProfile {
    /// An empty profile with every optional field unknown.
    pub fn empty(id: String, kind: DeviceKind, vendor: Vendor, model: String) -> Self {
        Self {
            id,
            kind,
            vendor,
            model,
            uuid: None,
            compute: ComputeCapability { architecture: GpuArchitecture::Unknown, supported_precisions: Vec::new(), tensor_cores: false, ray_tracing: false },
            memory: MemoryProfile::empty(),
            topology: TopologyProfile::empty(),
            cpu: None,
            driver_name: None,
            driver_version: None,
            driver_access_mode: DriverAccessMode::Unknown,
            runtime_version: None,
            mig_enabled: None,
            supported_backends: Vec::new(),
            role: GpuRole::Auto,
            role_source: RoleSource::Default,
            validation_evidence: Vec::new(),
            is_available: true,
            temperature_celsius: None,
            power_watts: None,
            utilization_percent: None,
        }
    }

    /// Role after resolving `Auto` from `display_attached`/device kind.
    pub fn effective_role(&self) -> GpuRole {
        resolve_gpu_role(self.kind, self.topology.display_attached, self.topology.display_attached_known, self.role)
    }

    /// Display protection follows the actual `display_attached` fact *and* an
    /// explicit `Display` role, not the GPU model name (plan §14.7).
    pub fn is_display_protected(&self) -> bool {
        self.topology.display_attached || matches!(self.effective_role(), GpuRole::Display)
    }

    pub fn is_excluded(&self) -> bool {
        matches!(self.role, GpuRole::Excluded) || matches!(self.effective_role(), GpuRole::Excluded)
    }

    /// Apply saved role assignments; unmatched devices keep their role. The
    /// assignment source becomes `UserSetting` (plan §14.7).
    pub fn apply_role_assignments(&mut self, assignments: &[DeviceRoleAssignment]) {
        if let Some(assignment) = assignments.iter().find(|a| a.device_id == self.id) {
            self.role = assignment.role;
            self.role_source = RoleSource::UserSetting;
        }
    }
}

/// Raw platform NVML probe data shared between `cfa4-platform` (FFI) and
/// `cfa4-tasks` (normalization). Keeping the boundary type here avoids a
/// `tasks -> platform` upward dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NvmlVirtualizationMode {
    None,
    Passthrough,
    VirtualGpu,
    HostVirtualGpu,
    HostVsga,
    Unknown(u32),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NvmlDevice {
    pub index: u32,
    pub name: String,
    pub uuid: Option<String>,
    pub pci_bus_id: Option<String>,
    pub vram_total_bytes: Option<u64>,
    pub available_vram_bytes: Option<u64>,
    pub temperature_celsius: Option<i32>,
    pub power_watts: Option<u32>,
    pub utilization_percent: Option<u8>,
    pub compute_capability: Option<(u8, u8)>,
    pub display_attached: Option<bool>,
    pub virtualization_mode: Option<NvmlVirtualizationMode>,
    pub mig_enabled: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NvmlProbe {
    pub driver_version: Option<String>,
    /// CUDA driver API version reported by NVML (`nvmlSystemGetCudaDriverVersion_v2`).
    pub cuda_version: Option<String>,
    pub devices: Vec<NvmlDevice>,
}

/// Hardware discovery state machine (plan §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HardwareDiscoveryState {
    Uninitialized,
    Probing,
    PartialResult,
    Normalizing,
    CapabilityCheck,
    Ready,
    DiscoveryFailed,
}

impl HardwareDiscoveryState {
    /// Returns `true` when the transition is allowed by plan §7.1.
    pub fn can_transition_to(&self, next: HardwareDiscoveryState) -> bool {
        use HardwareDiscoveryState::*;
        matches!(
            (self, next),
            (Probing, PartialResult | DiscoveryFailed | Normalizing)
                | (PartialResult | DiscoveryFailed, Normalizing)
                | (Normalizing, CapabilityCheck)
                | (CapabilityCheck, Ready)
                | (_, Probing) // Uninitialized, and DEVICE_CHANGE_EVENT re-probes from any state
        )
    }
}

/// Typed hardware discovery errors (plan §6.4). Partial results are kept apart
/// from total failures in [`HardwareProbeResult`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum HardwareDiscoveryError {
    #[error("hardware provider {provider} unavailable: {reason}")]
    ProviderUnavailable { provider: String, reason: String },
    #[error("cannot read {path}: {reason}")]
    Io { path: String, reason: String },
    #[error("cannot parse {path}: {reason}")]
    Parse { path: String, reason: String },
    #[error("hardware discovery cancelled")]
    Cancelled,
}

impl From<HardwareDiscoveryError> for crate::RuntimeError {
    fn from(value: HardwareDiscoveryError) -> Self {
        match value {
            HardwareDiscoveryError::Cancelled => crate::RuntimeError::Cancelled,
            other => crate::RuntimeError::DeviceUnavailable(other.to_string()),
        }
    }
}

/// One provider probe: what it found, whether the inventory is partial, and
/// the typed errors of the sub-sources that did not answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProbeResult {
    pub devices: Vec<DeviceProfile>,
    pub partial: bool,
    pub errors: Vec<HardwareDiscoveryError>,
}

/// User device restriction (plan §2.3, §14.7). `Excluded` devices are never
/// selected; `Preferred` devices outside the list require user approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UserDeviceSelection {
    /// Automatic: AHTO chooses among all compatible, allowed devices.
    Auto,
    /// Fixed: only the listed devices may be used.
    Fixed(Vec<DeviceId>),
    /// Preferred: the listed devices come first; other devices need user approval.
    Preferred(Vec<DeviceId>),
    /// Excluded: the listed devices may not be used; the rest stay automatic.
    Excluded(Vec<DeviceId>),
}

/// Optimisation profile of a task (CFA4-MODEL-RUNTIME-MANAGER-001 §9). It only
/// orders paths that are already validated and within tolerance; it never
/// admits a path the compatibility evaluation rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OptimizationProfile {
    /// The highest-fidelity precision.
    Quality,
    /// Measured time first, then measured VRAM peak (default).
    #[default]
    Balanced,
    /// The fastest measured path.
    Performance,
    /// The smallest measured VRAM peak.
    MemoryEfficient,
}

/// Estimated VRAM use by item, in bytes (CFA4-MODEL-RUNTIME-MANAGER-001 24B.2).
/// `None` is unknown; `Some(0)` means the path has no such item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VramBreakdown {
    pub weights_bytes: Option<u64>,
    pub kv_cache_bytes: Option<u64>,
    pub expert_cache_bytes: Option<u64>,
    pub scratch_bytes: Option<u64>,
    pub context_bytes: Option<u64>,
    pub driver_bytes: Option<u64>,
}

impl VramBreakdown {
    /// The sum of the known items: a lower bound of the need, `None` if nothing is known.
    #[must_use]
    pub fn known_total(&self) -> Option<u64> {
        [self.weights_bytes, self.kv_cache_bytes, self.expert_cache_bytes, self.scratch_bytes, self.context_bytes, self.driver_bytes]
            .into_iter()
            .flatten()
            .reduce(u64::saturating_add)
    }
}

/// Task requirements fed to the compatibility evaluator and planner (plan §6.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRequirements {
    pub task: InferenceTask,
    pub job_type: Option<String>,
    pub requires_gpu: bool,
    pub min_vram_bytes: Option<u64>,
    /// What is known about the VRAM need by item; it can only raise the planned budget.
    #[serde(default)]
    pub vram_breakdown: Option<VramBreakdown>,
    pub min_ram_bytes: Option<u64>,
    pub min_shared_memory_bytes: Option<u64>,
    /// Required model format, e.g. "basalt"; `None` means no format constraint.
    pub model_format: Option<String>,
    pub model_id: Option<ModelId>,
    /// Quantization scheme recorded for the model artifact (CFA4-NVIDIA-ADAPTIVE-
    /// INFERENCE-001 §5.2); `None` for an unquantized model. Callers must fill it
    /// for a quantized artifact, otherwise unquantized evidence would match.
    #[serde(default)]
    pub model_quantization: Option<String>,
    pub required_precision: Option<String>,
    pub needs_streaming: bool,
    pub needs_cancel: bool,
    pub user_device_selection: UserDeviceSelection,
    /// Per-task or saved role overrides; unmatched devices use the profile role.
    pub role_assignments: Vec<DeviceRoleAssignment>,
    /// Minimum evidence level for a task; defaults to `L3Functional`.
    pub required_validation_level: Option<ValidationLevel>,
    /// Explicit user approval to use a display-attached GPU for compute.
    pub allow_display_gpu_compute: bool,
    pub priority: u8,
    /// Ordering among validated paths; defaults to `Balanced`.
    #[serde(default)]
    pub optimization_profile: OptimizationProfile,
}

/// What a registered component is (CFA4-NVIDIA-ADAPTIVE-INFERENCE-001 §7.2).
/// Only an [`ComponentRole::Engine`] can be planned to run a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ComponentRole {
    Engine,
    Library,
    CachePolicy,
    Reference,
}

/// Why a component is hard-blocked; decides the blocked compatibility result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlockerKind {
    License,
    Security,
    Safety,
}

/// A structured hard blocker with the evidence that justifies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TechnologyBlocker {
    pub kind: BlockerKind,
    pub reason: String,
    /// Where the finding is recorded (audit section, commit, advisory id).
    pub evidence: Vec<String>,
}

/// Technology descriptor / manifest (plan §2.4, §6.2). Validation is a list of
/// concrete, version/device/driver/runtime/model-bound evidence records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TechnologyDescriptor {
    pub id: String,
    pub name: String,
    pub version: String,
    pub build_id: Option<String>,
    pub backend: BackendKind,
    pub role: ComponentRole,
    pub supported_architectures: Vec<GpuArchitecture>,
    /// Model formats the backend loads, e.g. "basalt"; empty means not declared.
    pub supported_model_formats: Vec<String>,
    /// Quantization schemes the backend loads, e.g. "q4_k_m"; empty means not declared.
    #[serde(default)]
    pub supported_quantizations: Vec<String>,
    /// Inference task capabilities the backend declares (e.g. "text_generation");
    /// empty means not declared.
    pub supported_tasks: Vec<String>,
    /// Functions the backend supports, e.g. "streaming", "cancel".
    pub supported_features: Vec<String>,
    /// Precisions the backend supports; empty means not declared.
    pub supported_precisions: Vec<String>,
    /// Dotted decimal minimum driver version (e.g. "620.73.04").
    pub min_driver_version: Option<String>,
    /// Dotted decimal minimum runtime version (e.g. "13.0").
    pub min_runtime_version: Option<String>,
    /// Driver access modes this backend supports; empty means not declared.
    pub supported_driver_access_modes: Vec<DriverAccessMode>,
    pub license: Option<String>,
    /// Explicit licence/security/safety blocker.
    pub blocker: Option<TechnologyBlocker>,
    /// Known limitations, surfaced to the user (plan §2.4).
    pub known_limitations: Vec<String>,
    /// Evidence records bound to concrete version/build/device/driver/runtime/model.
    pub validation_evidence: Vec<ValidationEvidence>,
}

/// Compatibility evaluation outcome values (plan §2.5, §13.2, §20.8.3).
/// `InsufficientResources` and `MissingDependency` are deliberately distinct
/// from the global `Unsupported`/blocker outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CompatibilityResult {
    /// Matching validation evidence exists for this combination.
    Validated,
    /// Can work, but there is no matching CFA4 validation evidence; requires
    /// explicit user approval and is never auto-selected.
    Experimental,
    InsufficientResources,
    MissingDependency,
    Unsupported,
    BlockedLicense,
    BlockedSecurity,
    ExcludedByUser,
    DeviceUnavailable,
}

impl CompatibilityResult {
    /// True only for a validated result; callers must also check
    /// [`CompatibilityReport::requires_user_approval`] / `is_auto_selectable`.
    pub fn is_validated(self) -> bool {
        matches!(self, Self::Validated)
    }
}

/// One structured compatibility gate outcome (plan §2.5, §6.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompatibilityGate {
    License,
    Security,
    ComponentRole,
    DeviceAvailability,
    DeviceKind,
    UserSelection,
    GpuRole,
    DisplayProtection,
    BackendCapability,
    Architecture,
    Driver,
    Runtime,
    DriverAccessMode,
    ModelFormat,
    RequiredFeature,
    Precision,
    Memory,
    ValidationEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateStatus {
    Passed,
    /// Passed with an unknown/soft condition: the result is at most `Experimental`.
    Warning,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateEvaluation {
    pub gate: CompatibilityGate,
    pub status: GateStatus,
    pub reason: String,
}

/// Compatibility report (plan §2.5, §6.2). `result` is the per-evaluation
/// decision; `TechnologyStatus` remains the registry lifecycle, linked through
/// `validation_evidence` and `validation_level`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityReport {
    pub technology_id: String,
    pub device_id: Option<DeviceId>,
    pub result: CompatibilityResult,
    pub validation_level: Option<ValidationLevel>,
    pub validation_evidence: Option<ValidationEvidence>,
    pub gates: Vec<GateEvaluation>,
    pub reasons: Vec<String>,
    pub requires_user_approval: bool,
    pub display_protected: bool,
    pub role: Option<GpuRole>,
}

impl CompatibilityReport {
    /// Automatic selection requires a validated result and no approval flag.
    pub fn is_auto_selectable(&self) -> bool {
        self.result == CompatibilityResult::Validated && !self.requires_user_approval
    }
}

/// Execution mode for multi-GPU strategies (plan §4.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutionMode {
    SingleDevice,
    PipelineLayerSplit,
    TensorParallel,
    ExpertParallel,
    ExpertCachePeer,
    GpuComputePlusCpuOffload,
    IndependentTasks,
    HybridPipeline,
}

/// Kernel and precision selection (plan §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KernelSelection {
    pub kernel: String,
    pub precision: String,
    pub quantization: Option<String>,
}

/// Structured throughput estimate (plan §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThroughputEstimate {
    pub tokens_per_second: Option<u64>,
    pub frames_per_second: Option<u64>,
    pub bytes_per_second: Option<u64>,
    pub confidence: EstimateConfidence,
}

/// I/O and storage strategy (plan §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoStorageStrategy {
    pub io_mode: String,
    pub storage_path: Option<PathBuf>,
    pub mmap: bool,
    pub pinned_staging_bytes: Option<u64>,
}

impl Default for IoStorageStrategy {
    fn default() -> Self {
        Self { io_mode: "unspecified".into(), storage_path: None, mmap: false, pinned_staging_bytes: None }
    }
}

/// Structured fallback plan (plan §6.3, §8). A fallback is never silent: the
/// caller sees the backend/device change and whether the user must be notified.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackPlan {
    pub backend_id: Option<String>,
    pub device_ids: Vec<DeviceId>,
    pub execution_mode: Option<ExecutionMode>,
    pub reason: String,
    pub requires_user_notice: bool,
}

/// Selected device role recorded in an Execution Plan (plan §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectedDeviceRole {
    pub device_id: DeviceId,
    pub role: GpuRole,
    pub display_protected: bool,
}

/// A versioned execution plan (plan §2.6, §6.3, §20.8.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionPlan {
    /// Schema version of this record, separate from the plan revision.
    pub schema_version: u32,
    pub plan_id: String,
    pub plan_version: u32,
    pub task_id: String,
    pub task_type: String,
    pub model_id: Option<String>,
    pub media_asset_ids: Vec<String>,
    pub backend_id: String,
    pub backend_version: String,
    pub backend_build_id: Option<String>,
    pub selected_devices: Vec<DeviceId>,
    pub selected_device_roles: Vec<SelectedDeviceRole>,
    pub display_protection_applied: bool,
    pub execution_mode: ExecutionMode,
    pub kernel_selection: KernelSelection,
    pub vram_budget_bytes: Option<u64>,
    /// The items behind the VRAM need, as the caller gave them.
    #[serde(default)]
    pub vram_breakdown: Option<VramBreakdown>,
    pub ram_budget_bytes: Option<u64>,
    pub pinned_ram_budget_bytes: Option<u64>,
    pub cache_policy: Option<String>,
    pub kv_cache_policy: Option<String>,
    pub cpu_threads: Option<u32>,
    pub io_storage_strategy: IoStorageStrategy,
    pub estimated_ttft_ms: Option<u64>,
    pub estimated_throughput: Option<ThroughputEstimate>,
    pub estimated_total_ms: Option<u64>,
    pub quality_status: TechnologyStatus,
    pub fallback_plan: Option<FallbackPlan>,
    pub rationale: String,
    pub requires_user_approval: bool,
}

/// A resource reservation (plan §2.7, §6.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceReservation {
    pub reservation_id: String,
    pub device_ids: Vec<DeviceId>,
    pub vram_bytes: u64,
    pub ram_bytes: u64,
    pub pinned_ram_bytes: u64,
    pub cpu_threads: u32,
}

/// A benchmark record (plan §8, §11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchmarkRecord {
    pub record_id: String,
    pub technology_id: String,
    pub upstream_commit: Option<String>,
    pub adapter_version: Option<String>,
    pub device_id: DeviceId,
    pub driver_version: Option<String>,
    pub runtime_version: Option<String>,
    pub cpu: Option<String>,
    pub ram_bytes: Option<u64>,
    pub numa_node: Option<u32>,
    pub storage: Option<String>,
    pub backend_version: String,
    pub model_id: Option<String>,
    pub model_hash: Option<String>,
    pub quantization: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub context_length: Option<u32>,
    pub batch_size: Option<u32>,
    pub concurrency: Option<u32>,
    pub cache_policy: Option<String>,
    pub multi_gpu_mode: Option<ExecutionMode>,
    pub temperature_celsius: Option<i32>,
    pub repeats: u32,
    pub cold_start_ms: Option<u64>,
    pub warm_ttft_ms: Option<u64>,
    pub prefill_tokens_per_sec: Option<u64>,
    pub decode_tokens_per_sec: Option<u64>,
    pub peak_vram_bytes: Option<u64>,
    pub peak_ram_bytes: Option<u64>,
}

/// A decision record (plan §2.6, §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionRecord {
    pub decision_id: String,
    pub plan_id: String,
    pub inputs: BTreeMap<String, String>,
    pub chosen_backend: String,
    pub rejected_candidates: Vec<String>,
    pub rationale: String,
    pub timestamp_ms: u64,
}

// ---------------------------------------------------------------------------
// Provider traits (plan §6.1). These are the AHTO Core entry points. They
// complement, and never replace, the runtime traits.
// ---------------------------------------------------------------------------

/// Hardware discovery entry point (plan §6.1). Partial results stay in
/// `Ok(HardwareProbeResult { partial: true, errors, .. })`; a total failure is
/// the typed `Err`.
#[async_trait]
pub trait HardwareProvider: Send + Sync {
    async fn probe(&self) -> Result<HardwareProbeResult, HardwareDiscoveryError>;
}

/// Normalized device inventory (plan §6.1).
#[async_trait]
pub trait DeviceInventory: Send + Sync {
    async fn list_devices(&self) -> Result<Vec<DeviceProfile>, HardwareDiscoveryError>;
}

/// Capability provider (plan §6.1).
#[async_trait]
pub trait CapabilityProvider: Send + Sync {
    async fn capabilities(&self, device: &DeviceProfile) -> Result<Vec<String>, crate::RuntimeError>;
}

/// Technology backend metadata (plan §6.1). Complements
/// `RuntimeProviderFactory::provider_id()`.
#[async_trait]
pub trait TechnologyBackend: Send + Sync {
    fn backend_id(&self) -> &'static str;
    async fn descriptor(&self) -> Result<TechnologyDescriptor, crate::RuntimeError>;
}

/// Compatibility evaluator (plan §2.5, §6.1).
#[async_trait]
pub trait CompatibilityEvaluator: Send + Sync {
    async fn evaluate(
        &self,
        technology: &TechnologyDescriptor,
        device: Option<&DeviceProfile>,
        requirements: &TaskRequirements,
    ) -> Result<CompatibilityReport, crate::RuntimeError>;
}

/// Execution planner (plan §2.6, §6.1).
#[async_trait]
pub trait ExecutionPlanner: Send + Sync {
    async fn plan(
        &self,
        requirements: &TaskRequirements,
        candidates: &[TechnologyDescriptor],
        devices: &[DeviceProfile],
    ) -> Result<ExecutionPlan, crate::RuntimeError>;
}

/// Resource scheduler (plan §2.7, §6.1). The concrete implementation lives in
/// `cfa4-tasks` (ACS); this trait is the AHTO-facing contract.
#[async_trait]
pub trait ResourceScheduler: Send + Sync {
    async fn reserve(&self, plan: &ExecutionPlan) -> Result<ResourceReservation, crate::RuntimeError>;
    async fn release(&self, reservation_id: &str) -> Result<(), crate::RuntimeError>;
}

/// Benchmark provider (plan §6.1).
#[async_trait]
pub trait BenchmarkProvider: Send + Sync {
    async fn record(&self, record: BenchmarkRecord) -> Result<(), crate::RuntimeError>;
}

/// Policy provider (plan §6.1).
#[async_trait]
pub trait PolicyProvider: Send + Sync {
    async fn is_allowed(&self, plan: &ExecutionPlan) -> Result<bool, crate::RuntimeError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile() -> DeviceProfile {
        let mut p = DeviceProfile::empty("gpu:uuid:1".into(), DeviceKind::Gpu, Vendor::Nvidia, "RTX A4000".into());
        p.uuid = Some("uuid-1".into());
        p.compute = ComputeCapability {
            architecture: GpuArchitecture::NvidiaSm { major: 8, minor: 6 },
            supported_precisions: vec!["fp32".into(), "fp16".into(), "bf16".into(), "int8".into()],
            tensor_cores: true,
            ray_tracing: true,
        };
        p.memory.dedicated_vram_total_bytes = Some(16 << 30);
        p.memory.dedicated_vram_available_bytes = Some(12 << 30);
        p.memory.memory_model = MemoryModel::Dedicated;
        p.memory.total_ram_bytes = Some(64 << 30);
        p.memory.available_ram_bytes = Some(48 << 30);
        p.memory.swap_total_bytes = Some(4 << 30);
        p.memory.swap_free_bytes = Some(2 << 30);
        p.memory.pinned_ram_limit_bytes = Some(8 << 30);
        p.topology.pci_bus_id = Some("0000:07:00.0".into());
        p.topology.numa_node = Some(0);
        p.topology.peer_to_peer_supported = Some(false);
        p.topology.display_attached = false;
        p.topology.display_attached_known = true;
        p.driver_version = Some("620.73.04".into());
        p.runtime_version = Some("13.4".into());
        p.driver_access_mode = DriverAccessMode::Native;
        p.temperature_celsius = Some(42);
        p.power_watts = Some(90);
        p.utilization_percent = Some(10);
        p
    }

    #[test]
    fn device_profile_round_trips_through_json() {
        let p = sample_profile();
        let j = serde_json::to_string(&p).unwrap();
        let back: DeviceProfile = serde_json::from_str(&j).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn hardware_discovery_state_machine() {
        use HardwareDiscoveryState::*;
        assert!(Uninitialized.can_transition_to(Probing));
        assert!(Probing.can_transition_to(PartialResult));
        assert!(Probing.can_transition_to(DiscoveryFailed));
        assert!(Probing.can_transition_to(Normalizing));
        assert!(PartialResult.can_transition_to(Normalizing));
        assert!(Normalizing.can_transition_to(CapabilityCheck));
        assert!(CapabilityCheck.can_transition_to(Ready));
        // DEVICE_CHANGE_EVENT re-probes from any state.
        assert!(Ready.can_transition_to(Probing));
        assert!(!Uninitialized.can_transition_to(Ready));
        assert!(!Ready.can_transition_to(CapabilityCheck));
    }

    #[test]
    fn cpu_profile_round_trips_through_json() {
        let p = CpuProfile {
            physical_cores: Some(22),
            logical_threads: Some(88),
            instruction_sets: vec!["sse4_2".into(), "avx2".into()],
            numa_nodes: Some(2),
            affinity_cpus: Some("0-87".into()),
        };
        let j = serde_json::to_string(&p).unwrap();
        let back: CpuProfile = serde_json::from_str(&j).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn technology_status_chain_is_ordered() {
        assert!(TechnologyStatus::Discovered.rank() < TechnologyStatus::LicenseReviewed.rank());
        assert!(TechnologyStatus::BuildValidated.rank() < TechnologyStatus::DeviceValidated.rank());
        assert!(TechnologyStatus::DeviceValidated.proves_device_validation());
        assert!(!TechnologyStatus::BuildValidated.proves_device_validation());
        assert!(!TechnologyStatus::Blocked.proves_device_validation());
    }

    #[test]
    fn user_device_selection_round_trips_including_excluded() {
        for selection in [
            UserDeviceSelection::Auto,
            UserDeviceSelection::Fixed(vec!["gpu:0".into()]),
            UserDeviceSelection::Preferred(vec!["gpu:0".into(), "gpu:1".into()]),
            UserDeviceSelection::Excluded(vec!["gpu:1".into()]),
        ] {
            let j = serde_json::to_string(&selection).unwrap();
            let back: UserDeviceSelection = serde_json::from_str(&j).unwrap();
            assert_eq!(back, selection);
        }
    }

    #[test]
    fn roles_resolve_from_display_attachment_and_saved_settings() {
        let mut gpu = sample_profile();
        gpu.topology.display_attached_known = false;
        assert_eq!(gpu.effective_role(), GpuRole::Auto, "unknown display attachment stays unresolved");
        gpu.topology.display_attached_known = true;
        assert_eq!(gpu.effective_role(), GpuRole::Compute);
        assert!(!gpu.is_display_protected());

        gpu.topology.display_attached = true;
        gpu.topology.display_attached_known = true;
        assert_eq!(gpu.effective_role(), GpuRole::Display);
        assert!(gpu.is_display_protected());

        gpu.apply_role_assignments(&[DeviceRoleAssignment { device_id: gpu.id.clone(), role: GpuRole::Compute }]);
        assert_eq!(gpu.effective_role(), GpuRole::Compute);
        assert_eq!(gpu.role_source, RoleSource::UserSetting);
        assert!(gpu.is_display_protected(), "display attachment still protects the display GPU");

        gpu.apply_role_assignments(&[DeviceRoleAssignment { device_id: gpu.id.clone(), role: GpuRole::Excluded }]);
        assert!(gpu.is_excluded());
    }

    #[test]
    fn shared_memory_is_not_dedicated_vram() {
        let mut igpu = DeviceProfile::empty("gpu:pci:0000:00:02.0".into(), DeviceKind::Gpu, Vendor::Intel, "Intel iGPU".into());
        igpu.memory.memory_model = MemoryModel::SharedSystem;
        igpu.memory.shared_system_memory_total_bytes = Some(32 << 30);
        igpu.memory.total_ram_bytes = Some(32 << 30);
        assert!(!igpu.memory.has_dedicated_vram());
        assert_eq!(igpu.memory.dedicated_vram_total_bytes, None);
        assert_eq!(igpu.memory.shared_system_memory_total_bytes, Some(32 << 30));
    }

    #[test]
    fn evidence_matches_only_the_exact_dimensions() {
        let evidence = ValidationEvidence {
            technology_id: "amperite".into(),
            technology_version: "0.1.0".into(),
            build_id: Some("build-1".into()),
            device_id: Some("gpu:uuid:1".into()),
            driver_version: Some("620.73.04".into()),
            runtime_version: Some("13.4".into()),
            model_id: Some("model-a".into()),
            quantization: Some("Q4".into()),
            level: ValidationLevel::L5Performance,
            status: TechnologyStatus::PerformanceValidated,
            verified_at_ms: Some(1),
            notes: vec![],
        };
        let mut context = ValidationContext {
            technology_id: "amperite".into(),
            technology_version: "0.1.0".into(),
            build_id: Some("build-1".into()),
            device_id: Some("gpu:uuid:1".into()),
            driver_version: Some("620.73.04".into()),
            runtime_version: Some("13.4".into()),
            model_id: Some("model-a".into()),
            quantization: Some("Q4".into()),
        };
        assert!(evidence.matches(&context));

        context.quantization = Some("Q8".into());
        assert!(!evidence.matches(&context), "another scheme cannot borrow evidence");
        context.quantization = None;
        assert!(!evidence.matches(&context), "an unquantized model cannot borrow quantized evidence");
        let mut unquantized = evidence.clone();
        unquantized.quantization = None;
        context.quantization = Some("Q4".into());
        assert!(!unquantized.matches(&context), "unquantized evidence never validates a quantized model");
        context.quantization = Some("Q4".into());

        context.driver_version = Some("620.80.00".into());
        assert!(!evidence.matches(&context));

        context.driver_version = Some("620.73.04".into());
        context.model_id = Some("model-b".into());
        assert!(!evidence.matches(&context));

        context.model_id = Some("model-a".into());
        context.build_id = None;
        assert!(!evidence.matches(&context), "a different build cannot borrow evidence");
    }

    #[test]
    fn a_partial_vram_breakdown_reads_and_sums_without_overflow() {
        let items = VramBreakdown { weights_bytes: Some(1), ..VramBreakdown::default() };
        assert_eq!(serde_json::from_str::<VramBreakdown>(r#"{"weights_bytes":1}"#).unwrap(), items);
        assert_eq!(VramBreakdown::default().known_total(), None);
        assert_eq!(VramBreakdown { driver_bytes: Some(u64::MAX), ..items }.known_total(), Some(u64::MAX));
    }

    #[test]
    fn execution_plan_round_trips() {
        let plan = ExecutionPlan {
            schema_version: 1,
            plan_id: "p1".into(),
            plan_version: 2,
            task_id: "t1".into(),
            task_type: "llm".into(),
            model_id: Some("m1".into()),
            media_asset_ids: vec!["media-1".into()],
            backend_id: "amperite".into(),
            backend_version: "0.1.0".into(),
            backend_build_id: Some("build-1".into()),
            selected_devices: vec!["gpu:uuid:1".into()],
            selected_device_roles: vec![SelectedDeviceRole { device_id: "gpu:uuid:1".into(), role: GpuRole::Compute, display_protected: false }],
            display_protection_applied: false,
            execution_mode: ExecutionMode::SingleDevice,
            kernel_selection: KernelSelection { kernel: "amperite-cuda".into(), precision: "fp16".into(), quantization: Some("Q4".into()) },
            vram_budget_bytes: Some(12 << 30),
            vram_breakdown: None,
            ram_budget_bytes: Some(16 << 30),
            pinned_ram_budget_bytes: Some(2 << 30),
            cache_policy: Some("lru".into()),
            kv_cache_policy: Some("paged".into()),
            cpu_threads: Some(4),
            io_storage_strategy: IoStorageStrategy {
                io_mode: "mmap".into(),
                storage_path: Some(PathBuf::from("/models")),
                mmap: true,
                pinned_staging_bytes: Some(1 << 30),
            },
            estimated_ttft_ms: Some(200),
            estimated_throughput: Some(ThroughputEstimate {
                tokens_per_second: Some(40),
                frames_per_second: None,
                bytes_per_second: None,
                confidence: EstimateConfidence::Heuristic,
            }),
            estimated_total_ms: Some(5000),
            quality_status: TechnologyStatus::FunctionValidated,
            fallback_plan: Some(FallbackPlan {
                backend_id: Some("cpu".into()),
                device_ids: vec!["cpu:0".into()],
                execution_mode: Some(ExecutionMode::SingleDevice),
                reason: "GPU unavailable".into(),
                requires_user_notice: true,
            }),
            rationale: "capability match with validation evidence".into(),
            requires_user_approval: false,
        };
        let j = serde_json::to_string(&plan).unwrap();
        let back: ExecutionPlan = serde_json::from_str(&j).unwrap();
        assert_eq!(back, plan);
        let mut old = serde_json::to_value(&plan).unwrap();
        old.as_object_mut().unwrap().remove("vram_breakdown");
        assert_eq!(serde_json::from_value::<ExecutionPlan>(old).unwrap(), plan);
    }
}
