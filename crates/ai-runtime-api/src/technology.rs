//! Capability and Technology Registry manifest types
//! (CFA4-AMPERITE-INTEGRATION-001 FINAL 3.4, §2.4, F2).
//!
//! A [`TechnologyManifest`] is the persistent technology record: the frozen
//! AHTO capability contract ([`TechnologyDescriptor`], including concrete
//! [`ValidationEvidence`] records) plus provenance, licence/attribution,
//! build dependencies, integration mode and security/maintenance state. It
//! extends the existing runtime contract and never creates a parallel
//! registry: persistence lives in the existing PostgreSQL `ai.*` schema.
//!
//! The registry never downloads or installs anything; it only records
//! components already installed or approved by the user.

use serde::{Deserialize, Serialize};

use crate::{DeviceId, TechnologyDescriptor, TechnologyStatus, ValidationEvidence, ValidationLevel};

/// How a technology is integrated into CFA4 (plan §2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationMode {
    /// Linked as a native library.
    NativeLibrary,
    /// Runs in its own supervised process.
    SeparateProcess,
    /// Reached through a CFA4 adapter.
    Adapter,
    /// Research reference only; never auto-selected.
    ResearchReference,
}

impl IntegrationMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NativeLibrary => "native_library",
            Self::SeparateProcess => "separate_process",
            Self::Adapter => "adapter",
            Self::ResearchReference => "research_reference",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "native_library" => Some(Self::NativeLibrary),
            "separate_process" => Some(Self::SeparateProcess),
            "adapter" => Some(Self::Adapter),
            "research_reference" => Some(Self::ResearchReference),
            _ => None,
        }
    }
}

/// Security review state of a technology record (plan §2.4). `Blocked` is
/// an explicit blocker and keeps the candidate out of automatic selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecurityStatus {
    Unknown,
    Reviewed,
    Blocked,
}

impl SecurityStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Reviewed => "reviewed",
            Self::Blocked => "blocked",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "unknown" => Some(Self::Unknown),
            "reviewed" => Some(Self::Reviewed),
            "blocked" => Some(Self::Blocked),
            _ => None,
        }
    }
}

/// Upstream maintenance state of a technology record (plan §2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaintenanceStatus {
    Active,
    Maintenance,
    Archived,
    Unknown,
}

impl MaintenanceStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Maintenance => "maintenance",
            Self::Archived => "archived",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "maintenance" => Some(Self::Maintenance),
            "archived" => Some(Self::Archived),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

impl TechnologyStatus {
    /// Stable database/UI snake_case name of the lifecycle status.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Discovered => "discovered",
            Self::LicenseReviewed => "license_reviewed",
            Self::SourceReviewed => "source_reviewed",
            Self::BuildValidated => "build_validated",
            Self::DeviceValidated => "device_validated",
            Self::FunctionValidated => "function_validated",
            Self::QualityValidated => "quality_validated",
            Self::PerformanceValidated => "performance_validated",
            Self::StabilityValidated => "stability_validated",
            Self::ApprovedForAutoSelection => "approved_for_auto_selection",
            Self::Blocked => "blocked",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "discovered" => Some(Self::Discovered),
            "license_reviewed" => Some(Self::LicenseReviewed),
            "source_reviewed" => Some(Self::SourceReviewed),
            "build_validated" => Some(Self::BuildValidated),
            "device_validated" => Some(Self::DeviceValidated),
            "function_validated" => Some(Self::FunctionValidated),
            "quality_validated" => Some(Self::QualityValidated),
            "performance_validated" => Some(Self::PerformanceValidated),
            "stability_validated" => Some(Self::StabilityValidated),
            "approved_for_auto_selection" => Some(Self::ApprovedForAutoSelection),
            "blocked" => Some(Self::Blocked),
            _ => None,
        }
    }

    /// The one allowed next lifecycle step (`None` at `ApprovedForAutoSelection`
    /// and `Blocked`). `Blocked` may follow any status; no status follows `Blocked`
    /// without a fresh validation record.
    pub fn next(self) -> Option<Self> {
        match self {
            Self::Discovered => Some(Self::LicenseReviewed),
            Self::LicenseReviewed => Some(Self::SourceReviewed),
            Self::SourceReviewed => Some(Self::BuildValidated),
            Self::BuildValidated => Some(Self::DeviceValidated),
            Self::DeviceValidated => Some(Self::FunctionValidated),
            Self::FunctionValidated => Some(Self::QualityValidated),
            Self::QualityValidated => Some(Self::PerformanceValidated),
            Self::PerformanceValidated => Some(Self::StabilityValidated),
            Self::StabilityValidated => Some(Self::ApprovedForAutoSelection),
            Self::ApprovedForAutoSelection | Self::Blocked => None,
        }
    }

    /// Whether `next` may follow `self` in the mandatory status chain
    /// (plan §2.4): exactly one step forward, or `Blocked` at any point.
    pub fn can_follow(self, next: Self) -> bool {
        if next.is_blocked() {
            return true;
        }
        if self.is_blocked() {
            return false;
        }
        self.next() == Some(next)
    }

    /// Minimum validation level that proves this lifecycle status. A status
    /// claim without its level is refused rather than trusted.
    pub fn required_level(self) -> Option<ValidationLevel> {
        match self {
            Self::Discovered | Self::LicenseReviewed | Self::SourceReviewed => Some(ValidationLevel::L0Metadata),
            Self::BuildValidated => Some(ValidationLevel::L1Build),
            Self::DeviceValidated => Some(ValidationLevel::L2DeviceSmoke),
            Self::FunctionValidated => Some(ValidationLevel::L3Functional),
            Self::QualityValidated => Some(ValidationLevel::L4Quality),
            Self::PerformanceValidated => Some(ValidationLevel::L5Performance),
            Self::StabilityValidated | Self::ApprovedForAutoSelection => Some(ValidationLevel::L6Stability),
            Self::Blocked => None,
        }
    }
}

impl ValidationLevel {
    /// Stable database/UI snake_case name of the validation level.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::L0Metadata => "l0_metadata",
            Self::L1Build => "l1_build",
            Self::L2DeviceSmoke => "l2_device_smoke",
            Self::L3Functional => "l3_functional",
            Self::L4Quality => "l4_quality",
            Self::L5Performance => "l5_performance",
            Self::L6Stability => "l6_stability",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "l0_metadata" => Some(Self::L0Metadata),
            "l1_build" => Some(Self::L1Build),
            "l2_device_smoke" => Some(Self::L2DeviceSmoke),
            "l3_functional" => Some(Self::L3Functional),
            "l4_quality" => Some(Self::L4Quality),
            "l5_performance" => Some(Self::L5Performance),
            "l6_stability" => Some(Self::L6Stability),
            _ => None,
        }
    }
}

/// One build dependency recorded with the technology manifest (plan §2.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildDependency {
    pub name: String,
    pub version: Option<String>,
    pub license: Option<String>,
    pub source_url: Option<String>,
}

/// The Technology Registry record for one concrete technology version/build
/// (plan §2.4). The `descriptor` carries the capability model and the
/// version/build/device/driver/runtime/model-bound validation evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TechnologyManifest {
    /// Capability and evidence contract used by the compatibility evaluator.
    pub descriptor: TechnologyDescriptor,
    /// Project/upstream URL (provenance);
    pub project_url: String,
    /// Licence attribution text kept with the record.
    pub attribution: String,
    /// Pinned upstream source commit, when known.
    pub source_commit: Option<String>,
    /// Upstream source tag, when known.
    pub source_tag: Option<String>,
    /// Build dependencies and their licence metadata.
    pub dependencies: Vec<BuildDependency>,
    /// How the technology integrates into CFA4.
    pub integration_mode: IntegrationMode,
    /// Security review state.
    pub security_status: SecurityStatus,
    /// Upstream maintenance state.
    pub maintenance_status: MaintenanceStatus,
}

/// Why a validation-evidence record cannot be bound to a concrete
/// technology version/build/device/driver/runtime, or that it is not usable
/// for its claimed lifecycle status. `None` means the binding is acceptable.
///
/// The lifecycle chain (plan §2.4) is bound to concrete versions; a build
/// status needs a build id, a device-or-later status needs the device,
/// driver and runtime, and `ApprovedForAutoSelection` needs L6 stability
/// evidence. `Blocked` may be recorded at any point, with or without device
/// details. A different version or build never inherits evidence.
pub fn validation_binding_error(evidence: &ValidationEvidence) -> Option<String> {
    if evidence.technology_id.trim().is_empty() {
        return Some("validation evidence needs a technology id".into());
    }
    if evidence.technology_version.trim().is_empty() {
        return Some("validation evidence needs a concrete technology version".into());
    }
    if matches!(evidence.status, TechnologyStatus::Blocked) {
        return None;
    }
    if evidence.status.rank() >= TechnologyStatus::BuildValidated.rank() && evidence.build_id.as_deref().is_none_or(|build| build.trim().is_empty()) {
        return Some(format!("{:?} validation evidence needs a concrete build id", evidence.status));
    }
    if evidence.status.proves_device_validation() {
        if evidence.device_id.as_deref().is_none_or(|id| id.trim().is_empty()) {
            return Some(format!("{:?} validation evidence needs a concrete device id", evidence.status));
        }
        if evidence.driver_version.as_deref().is_none_or(|v| v.trim().is_empty()) {
            return Some(format!("{:?} validation evidence needs a concrete driver version", evidence.status));
        }
        if evidence.runtime_version.as_deref().is_none_or(|v| v.trim().is_empty()) {
            return Some(format!("{:?} validation evidence needs a concrete runtime version", evidence.status));
        }
    }
    if let Some(required) = evidence.status.required_level()
        && !evidence.level.at_least(required)
    {
        return Some(format!("{:?} validation evidence needs at least {:?} (got {:?})", evidence.status, required, evidence.level));
    }
    None
}

/// One cell of the registry's validation/compatibility matrix: what the
/// stored technology record proves for one exact version/build/device/driver/
/// runtime/model/quantization context (plan §2.4).
///
/// Full task-level compatibility (gates, resources, user policy) remains the
/// job of the Compatibility Evaluator and Execution Planner (F3). This row
/// reports only the registry's exact evidence match and the lifecycle state
/// bound to it; a manifest-level security/licence block marks the row blocked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityMatrixRow {
    pub technology_id: String,
    pub technology_version: String,
    pub build_id: Option<String>,
    pub device_id: DeviceId,
    pub driver_version: Option<String>,
    pub runtime_version: Option<String>,
    pub model_id: Option<String>,
    pub quantization: Option<String>,
    pub status: TechnologyStatus,
    pub validation_level: Option<ValidationLevel>,
    pub approved_for_auto_selection: bool,
    pub matched_evidence: Option<ValidationEvidence>,
    pub reason: String,
}

impl CompatibilityMatrixRow {
    /// Only an exact, valid, unblocked `ApprovedForAutoSelection` L6 record
    /// permits automatic selection (plan §2.4, §2.5). Build or device
    /// evidence alone never does.
    pub fn is_auto_selectable(&self) -> bool {
        self.approved_for_auto_selection
            && self.status == TechnologyStatus::ApprovedForAutoSelection
            && self.validation_level.is_some_and(|level| level.at_least(ValidationLevel::L6Stability))
            && self.matched_evidence.as_ref().is_some_and(|evidence| validation_binding_error(evidence).is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BackendKind, DriverAccessMode, GpuArchitecture};

    fn manifest() -> TechnologyManifest {
        TechnologyManifest {
            descriptor: TechnologyDescriptor {
                id: "amperite".into(),
                name: "Amperite".into(),
                version: "0.1.0".into(),
                build_id: Some("build-1".into()),
                backend: BackendKind::Cuda,
                role: crate::ComponentRole::Engine,
                supported_architectures: vec![GpuArchitecture::NvidiaSm { major: 8, minor: 6 }],
                supported_model_formats: vec!["basalt".into()],
                supported_quantizations: Vec::new(),
                supported_tasks: vec!["text_generation".into()],
                supported_features: vec!["streaming".into(), "cancel".into()],
                supported_precisions: vec!["fp32".into(), "fp16".into()],
                min_driver_version: Some("620.73.04".into()),
                min_runtime_version: Some("13.0".into()),
                supported_driver_access_modes: vec![DriverAccessMode::Native],
                license: Some("MIT".into()),
                blocker: None,
                known_limitations: vec!["sm_86 only".into()],
                validation_evidence: Vec::new(),
            },
            project_url: "https://example.org/amperite".into(),
            attribution: "MIT licence, upstream contributors".into(),
            source_commit: Some("0123456789abcdef".into()),
            source_tag: Some("v0.1.0".into()),
            dependencies: vec![BuildDependency {
                name: "cuda".into(),
                version: Some("13.0".into()),
                license: Some("NVIDIA CUDA EULA".into()),
                source_url: None,
            }],
            integration_mode: IntegrationMode::Adapter,
            security_status: SecurityStatus::Reviewed,
            maintenance_status: MaintenanceStatus::Active,
        }
    }

    #[test]
    fn manifest_round_trips_through_json() {
        let record = manifest();
        let json = serde_json::to_string(&record).expect("serialize");
        let back: TechnologyManifest = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, record);
    }

    #[test]
    fn validation_binding_requires_the_concrete_dimensions_of_the_status() {
        let evidence = ValidationEvidence {
            technology_id: "amperite".into(),
            technology_version: "0.1.0".into(),
            build_id: Some("build-1".into()),
            device_id: Some("gpu:uuid:1".into()),
            driver_version: Some("620.73.04".into()),
            runtime_version: Some("13.4".into()),
            model_id: Some("model-a".into()),
            quantization: Some("Q4".into()),
            level: ValidationLevel::L3Functional,
            status: TechnologyStatus::FunctionValidated,
            verified_at_ms: Some(1),
            notes: Vec::new(),
        };
        assert_eq!(validation_binding_error(&evidence), None);

        let mut missing_device = evidence.clone();
        missing_device.device_id = None;
        assert!(validation_binding_error(&missing_device).is_some());

        let mut missing_driver = evidence.clone();
        missing_driver.driver_version = None;
        assert!(validation_binding_error(&missing_driver).is_some());

        let mut missing_runtime = evidence.clone();
        missing_runtime.runtime_version = None;
        assert!(validation_binding_error(&missing_runtime).is_some());

        let mut build_only = evidence.clone();
        build_only.status = TechnologyStatus::BuildValidated;
        build_only.level = ValidationLevel::L1Build;
        build_only.build_id = None;
        assert!(validation_binding_error(&build_only).is_some());

        let mut auto = evidence;
        auto.status = TechnologyStatus::ApprovedForAutoSelection;
        auto.level = ValidationLevel::L5Performance;
        assert!(validation_binding_error(&auto).is_some());
        auto.level = ValidationLevel::L6Stability;
        assert_eq!(validation_binding_error(&auto), None);

        let mut weak_device = ValidationEvidence {
            technology_id: "amperite".into(),
            technology_version: "0.1.0".into(),
            build_id: Some("build-1".into()),
            device_id: Some("gpu:uuid:1".into()),
            driver_version: Some("620.73.04".into()),
            runtime_version: Some("13.4".into()),
            model_id: None,
            quantization: None,
            level: ValidationLevel::L0Metadata,
            status: TechnologyStatus::DeviceValidated,
            verified_at_ms: None,
            notes: Vec::new(),
        };
        assert!(validation_binding_error(&weak_device).is_some(), "device status needs at least device smoke");
        weak_device.level = ValidationLevel::L2DeviceSmoke;
        assert_eq!(validation_binding_error(&weak_device), None);

        let blocked = ValidationEvidence {
            technology_id: "amperite".into(),
            technology_version: "0.1.0".into(),
            build_id: None,
            device_id: None,
            driver_version: None,
            runtime_version: None,
            model_id: None,
            quantization: None,
            level: ValidationLevel::L0Metadata,
            status: TechnologyStatus::Blocked,
            verified_at_ms: None,
            notes: vec!["licence blocker".into()],
        };
        assert_eq!(validation_binding_error(&blocked), None);
    }

    #[test]
    fn registry_enums_have_stable_text_forms() {
        for mode in [IntegrationMode::NativeLibrary, IntegrationMode::SeparateProcess, IntegrationMode::Adapter, IntegrationMode::ResearchReference] {
            assert_eq!(IntegrationMode::parse(mode.as_str()), Some(mode));
        }
        for status in [SecurityStatus::Unknown, SecurityStatus::Reviewed, SecurityStatus::Blocked] {
            assert_eq!(SecurityStatus::parse(status.as_str()), Some(status));
        }
        for status in [MaintenanceStatus::Active, MaintenanceStatus::Maintenance, MaintenanceStatus::Archived, MaintenanceStatus::Unknown] {
            assert_eq!(MaintenanceStatus::parse(status.as_str()), Some(status));
        }
        assert_eq!(IntegrationMode::parse("bogus"), None);
        assert_eq!(SecurityStatus::parse("bogus"), None);
        assert_eq!(MaintenanceStatus::parse("bogus"), None);
        for status in [
            TechnologyStatus::Discovered,
            TechnologyStatus::LicenseReviewed,
            TechnologyStatus::SourceReviewed,
            TechnologyStatus::BuildValidated,
            TechnologyStatus::DeviceValidated,
            TechnologyStatus::FunctionValidated,
            TechnologyStatus::QualityValidated,
            TechnologyStatus::PerformanceValidated,
            TechnologyStatus::StabilityValidated,
            TechnologyStatus::ApprovedForAutoSelection,
            TechnologyStatus::Blocked,
        ] {
            assert_eq!(TechnologyStatus::parse(status.as_str()), Some(status));
        }
        for level in [
            ValidationLevel::L0Metadata,
            ValidationLevel::L1Build,
            ValidationLevel::L2DeviceSmoke,
            ValidationLevel::L3Functional,
            ValidationLevel::L4Quality,
            ValidationLevel::L5Performance,
            ValidationLevel::L6Stability,
        ] {
            assert_eq!(ValidationLevel::parse(level.as_str()), Some(level));
        }
    }

    #[test]
    fn lifecycle_status_chain_is_strict_and_blocked_can_follow_any_step() {
        let chain = [
            TechnologyStatus::Discovered,
            TechnologyStatus::LicenseReviewed,
            TechnologyStatus::SourceReviewed,
            TechnologyStatus::BuildValidated,
            TechnologyStatus::DeviceValidated,
            TechnologyStatus::FunctionValidated,
            TechnologyStatus::QualityValidated,
            TechnologyStatus::PerformanceValidated,
            TechnologyStatus::StabilityValidated,
            TechnologyStatus::ApprovedForAutoSelection,
        ];
        for (i, from) in chain.iter().enumerate() {
            for (j, to) in chain.iter().enumerate() {
                assert_eq!(from.can_follow(*to), j == i + 1, "{from:?} -> {to:?}");
            }
            assert!(from.can_follow(TechnologyStatus::Blocked), "blocked may follow {from:?}");
            assert!(!from.can_follow(*from), "a status does not follow itself");
        }
        assert!(!TechnologyStatus::Blocked.can_follow(TechnologyStatus::Discovered));
        assert!(TechnologyStatus::Blocked.can_follow(TechnologyStatus::Blocked));
    }
}
