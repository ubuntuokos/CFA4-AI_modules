//! AHTO capability-based compatibility evaluator and execution planner
//! (CFA4-AMPERITE-INTEGRATION-001 FINAL 3.4, §2.5, §2.6, §6.1, §6.3, §8,
//! §13.2, §14.7, F1/F3).
//!
//! Decisions are based on capabilities, device roles, memory, dependencies and
//! concrete validation evidence — never on a GPU model-name allowlist. A model
//! name is display data only. Missing data is a warning (the result becomes
//! `Experimental` and needs explicit user approval); a missing driver/runtime is
//! `MissingDependency`; a known capacity shortage is `InsufficientResources`; a
//! known capability mismatch is `Unsupported`.
//!
//! Validation evidence is bound to technology version/build, device, driver,
//! runtime and model; a build success or evidence for another combination never
//! validates this one.
//!
//! The planner is a deterministic function of the requirements, policy,
//! candidates and devices (stable tie-break on technology/version/build and
//! device id). Every plan explains the chosen combination, the considered
//! alternatives, the rejected candidates, the validation level and the
//! fallback; [`DefaultExecutionPlanner::plan_with_decision`] also produces an
//! auditable [`DecisionRecord`].

use std::collections::BTreeMap;

use async_trait::async_trait;
use cfa4_ai_runtime_api::{
    BackendKind, BenchmarkRecord, BlockerKind, CompatibilityEvaluator, CompatibilityGate, CompatibilityReport, CompatibilityResult, ComponentRole,
    DecisionRecord, DeviceKind, DeviceProfile, DeviceRoleAssignment, DriverAccessMode, EstimateConfidence, ExecutionMode, ExecutionPlan, ExecutionPlanner,
    FallbackPlan, GateEvaluation, GateStatus, GpuRole, IoStorageStrategy, KernelSelection, OptimizationProfile, RoleSource, RuntimeError, SelectedDeviceRole,
    TaskRequirements, TechnologyDescriptor, TechnologyStatus, UserDeviceSelection, ValidationContext, ValidationEvidence, ValidationLevel, resolve_gpu_role,
};
use cfa4_ai_runtime_api::{GpuRule, GpuRuleContent, GpuRuleSet, device_fingerprint};

/// Maximum length of the persisted plan/decision rationale (hostile inputs).
const MAX_RATIONALE_CHARS: usize = 4096;
/// Maximum length of one candidate description in a plan or decision record.
const MAX_CANDIDATE_CHARS: usize = 512;
/// Maximum number of alternative/rejected entries kept in a decision record.
const MAX_RECORDED_CANDIDATES: usize = 256;

fn truncate_chars(value: &str, max: usize) -> String {
    value.chars().take(max).collect()
}

/// Dotted decimal version comparison (`"620.73.04"` vs `"615.71"`).
/// Missing parts count as zero; `None` when either version is not numeric.
fn version_at_least(actual: &str, minimum: &str) -> Option<bool> {
    let parse = |text: &str| -> Option<Vec<u64>> { text.trim().split('.').map(|p| p.parse().ok()).collect() };
    let (mut actual, mut minimum) = (parse(actual)?, parse(minimum)?);
    if actual.is_empty() || minimum.is_empty() {
        return None;
    }
    let len = actual.len().max(minimum.len());
    actual.resize(len, 0);
    minimum.resize(len, 0);
    Some(actual >= minimum)
}

fn effective_role(device: &DeviceProfile, assignments: &[DeviceRoleAssignment]) -> (GpuRole, RoleSource) {
    let (role, source) =
        assignments.iter().find(|a| a.device_id == device.id).map(|a| (a.role, RoleSource::UserSetting)).unwrap_or((device.role, device.role_source));
    let resolved = resolve_gpu_role(device.kind, device.topology.display_attached, device.topology.display_attached_known, role);
    (resolved, source)
}

fn same_optional(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a == b,
        (None, None) => true,
        _ => false,
    }
}

fn evidence_matches_context(evidence: &ValidationEvidence, context: &ValidationContext) -> bool {
    evidence.technology_id == context.technology_id
        && evidence.technology_version == context.technology_version
        && same_optional(&evidence.build_id, &context.build_id)
        && same_optional(&evidence.device_id, &context.device_id)
        && same_optional(&evidence.driver_version, &context.driver_version)
        && same_optional(&evidence.runtime_version, &context.runtime_version)
        && same_optional(&evidence.model_id, &context.model_id)
        && same_optional(&evidence.quantization, &context.quantization)
}

/// Capability, role, dependency, memory and validation-evidence evaluator.
#[derive(Debug, Clone, Copy, Default)]
pub struct CapabilityCompatibilityEvaluator;

struct ReportBuilder {
    technology_id: String,
    device_id: Option<String>,
    gates: Vec<GateEvaluation>,
    reasons: Vec<String>,
    wants_approval: bool,
    display_protected: bool,
    role: Option<GpuRole>,
    validation_level: Option<ValidationLevel>,
    validation_evidence: Option<ValidationEvidence>,
}

impl ReportBuilder {
    fn new(technology_id: String, device_id: Option<String>) -> Self {
        Self {
            technology_id,
            device_id,
            gates: Vec::new(),
            reasons: Vec::new(),
            wants_approval: false,
            display_protected: false,
            role: None,
            validation_level: None,
            validation_evidence: None,
        }
    }

    fn gate(&mut self, gate: CompatibilityGate, status: GateStatus, reason: impl Into<String>) {
        let reason = reason.into();
        if status != GateStatus::Passed {
            self.reasons.push(reason.clone());
        }
        self.gates.push(GateEvaluation { gate, status, reason });
    }

    fn block(&mut self, result: CompatibilityResult, gate: CompatibilityGate, reason: impl Into<String>) -> CompatibilityReport {
        self.gate(gate, GateStatus::Blocked, reason);
        self.finish(result)
    }

    fn finish(&self, result: CompatibilityResult) -> CompatibilityReport {
        CompatibilityReport {
            technology_id: self.technology_id.clone(),
            device_id: self.device_id.clone(),
            result,
            validation_level: self.validation_level,
            validation_evidence: self.validation_evidence.clone(),
            gates: self.gates.clone(),
            reasons: self.reasons.clone(),
            requires_user_approval: self.wants_approval,
            display_protected: self.display_protected,
            role: self.role,
        }
    }

    /// Warnings that leave the combination unresolved (unknown capability/memory).
    /// User-selection preference and explicit display approval are policy flags,
    /// not missing validation facts.
    fn has_unresolved_warning(&self) -> bool {
        self.gates.iter().any(|g| g.status == GateStatus::Warning && !matches!(g.gate, CompatibilityGate::UserSelection | CompatibilityGate::DisplayProtection))
    }

    fn has_blocked(&self) -> bool {
        self.gates.iter().any(|g| g.status == GateStatus::Blocked)
    }
}

#[async_trait]
impl CompatibilityEvaluator for CapabilityCompatibilityEvaluator {
    async fn evaluate(
        &self,
        technology: &TechnologyDescriptor,
        device: Option<&DeviceProfile>,
        requirements: &TaskRequirements,
    ) -> Result<CompatibilityReport, RuntimeError> {
        let mut report = ReportBuilder::new(technology.id.clone(), device.map(|d| d.id.clone()));

        // Mandatory gate: license and explicit blocker (plan §2.6).
        if let Some(blocker) = &technology.blocker {
            let (result, gate) = match blocker.kind {
                BlockerKind::License => (CompatibilityResult::BlockedLicense, CompatibilityGate::License),
                BlockerKind::Security | BlockerKind::Safety => (CompatibilityResult::BlockedSecurity, CompatibilityGate::Security),
            };
            return Ok(report.block(result, gate, format!("technology is blocked: {}", blocker.reason)));
        }
        match technology.license.as_deref().map(str::trim) {
            Some(license) if !license.is_empty() => report.gate(CompatibilityGate::License, GateStatus::Passed, format!("license reviewed: {license}")),
            _ => {
                return Ok(report.block(CompatibilityResult::BlockedLicense, CompatibilityGate::License, "license has not been reviewed"));
            }
        }

        if technology.role != ComponentRole::Engine {
            return Ok(report.block(
                CompatibilityResult::Unsupported,
                CompatibilityGate::ComponentRole,
                format!("{} is registered as {:?}, not as an engine that can run a task", technology.id, technology.role),
            ));
        }
        report.gate(CompatibilityGate::ComponentRole, GateStatus::Passed, "registered as an engine");

        let Some(device) = device else {
            return Ok(report.block(CompatibilityResult::Unsupported, CompatibilityGate::DeviceKind, "no device selected"));
        };

        if !device.is_available {
            return Ok(report.block(
                CompatibilityResult::DeviceUnavailable,
                CompatibilityGate::DeviceAvailability,
                format!("device {} is not available", device.id),
            ));
        }

        // User selection (plan §2.3, §14.7): Excluded and Fixed restrict; Preferred outside the
        // list needs explicit user approval.
        let mut preferred_outside = false;
        let selection_gate = match &requirements.user_device_selection {
            UserDeviceSelection::Auto => None,
            UserDeviceSelection::Fixed(ids) => {
                if ids.contains(&device.id) {
                    None
                } else {
                    return Ok(report.block(
                        CompatibilityResult::ExcludedByUser,
                        CompatibilityGate::UserSelection,
                        format!("device {} is not in the user's fixed selection", device.id),
                    ));
                }
            }
            UserDeviceSelection::Preferred(ids) => {
                if ids.contains(&device.id) {
                    None
                } else {
                    preferred_outside = true;
                    report.wants_approval = true;
                    Some(format!("device {} is not in the user's preferred list; explicit approval required", device.id))
                }
            }
            UserDeviceSelection::Excluded(ids) => {
                if ids.contains(&device.id) {
                    return Ok(report.block(
                        CompatibilityResult::ExcludedByUser,
                        CompatibilityGate::UserSelection,
                        format!("device {} is excluded by the user", device.id),
                    ));
                }
                None
            }
        };
        match selection_gate {
            Some(reason) => report.gate(CompatibilityGate::UserSelection, GateStatus::Warning, reason),
            None => report.gate(CompatibilityGate::UserSelection, GateStatus::Passed, "device selection allows this device"),
        }

        // GPU role (D13, §14.7). Role is capability/display-based; the model name is never used.
        let (role, _source) = effective_role(device, &requirements.role_assignments);
        report.role = Some(role);
        let display_protected = device.topology.display_attached || matches!(role, GpuRole::Display);
        report.display_protected = display_protected;

        if matches!(role, GpuRole::Excluded) {
            return Ok(report.block(
                CompatibilityResult::ExcludedByUser,
                CompatibilityGate::GpuRole,
                format!("device {} is assigned the Excluded role", device.id),
            ));
        }
        if requirements.requires_gpu && device.kind != DeviceKind::Gpu {
            return Ok(report.block(CompatibilityResult::Unsupported, CompatibilityGate::DeviceKind, format!("device {} is not a GPU", device.id)));
        }
        if device.kind == DeviceKind::Gpu && role == GpuRole::Auto {
            report.gate(CompatibilityGate::GpuRole, GateStatus::Warning, format!("device {} has unknown display attachment and no explicit role", device.id));
        } else {
            report.gate(CompatibilityGate::GpuRole, GateStatus::Passed, format!("effective role: {role:?}"));
        }

        if display_protected {
            if requirements.allow_display_gpu_compute {
                report.gate(
                    CompatibilityGate::DisplayProtection,
                    GateStatus::Warning,
                    format!("device {} is display-protected; compute use is explicitly approved by the user", device.id),
                );
            } else {
                return Ok(report.block(
                    CompatibilityResult::Unsupported,
                    CompatibilityGate::DisplayProtection,
                    format!("device {} is display-protected; compute requires explicit user approval (allow_display_gpu_compute)", device.id),
                ));
            }
        } else {
            report.gate(CompatibilityGate::DisplayProtection, GateStatus::Passed, "no display protection needed");
        }

        // Backend capability: empty list means unknown, not "unsupported".
        if device.supported_backends.is_empty() {
            report.gate(CompatibilityGate::BackendCapability, GateStatus::Warning, format!("device {} declares no backends", device.id));
        } else if device.supported_backends.contains(&technology.backend) {
            report.gate(CompatibilityGate::BackendCapability, GateStatus::Passed, format!("backend {:?} supported", technology.backend));
        } else {
            return Ok(report.block(
                CompatibilityResult::Unsupported,
                CompatibilityGate::BackendCapability,
                format!("device {} does not offer backend {:?}", device.id, technology.backend),
            ));
        }

        // Architecture gate: the descriptor lists validated/supported architecture families.
        if technology.supported_architectures.is_empty() {
            report.gate(CompatibilityGate::Architecture, GateStatus::Passed, "technology declares no architecture restriction");
        } else if device.compute.architecture == cfa4_ai_runtime_api::GpuArchitecture::Unknown {
            report.gate(CompatibilityGate::Architecture, GateStatus::Warning, format!("device {} architecture is unknown", device.id));
        } else if technology.supported_architectures.contains(&device.compute.architecture) {
            report.gate(CompatibilityGate::Architecture, GateStatus::Passed, format!("architecture {:?} is supported", device.compute.architecture));
        } else {
            return Ok(report.block(
                CompatibilityResult::Unsupported,
                CompatibilityGate::Architecture,
                format!(
                    "architecture {:?} is not supported by {} (supported: {:?})",
                    device.compute.architecture, technology.id, technology.supported_architectures
                ),
            ));
        }

        // Driver and runtime: unknown or older than the minimum is a missing dependency.
        for (gate, label, actual, minimum) in [
            (CompatibilityGate::Driver, "driver", device.driver_version.as_deref(), technology.min_driver_version.as_deref()),
            (CompatibilityGate::Runtime, "runtime", device.runtime_version.as_deref(), technology.min_runtime_version.as_deref()),
        ] {
            let Some(min) = minimum else {
                if actual.is_none() {
                    report.gate(gate, GateStatus::Warning, format!("{label} version is unknown"));
                } else {
                    report.gate(gate, GateStatus::Passed, format!("{label} version is not restricted"));
                }
                continue;
            };
            match actual {
                None => {
                    return Ok(report.block(CompatibilityResult::MissingDependency, gate, format!("{label} version is unknown; {min} or newer is required")));
                }
                Some(actual) => match version_at_least(actual, min) {
                    Some(true) => report.gate(gate, GateStatus::Passed, format!("{label} {actual} meets {min}")),
                    Some(false) => {
                        return Ok(report.block(CompatibilityResult::MissingDependency, gate, format!("{label} {actual} is older than required {min}")));
                    }
                    None => report.gate(gate, GateStatus::Warning, format!("cannot compare {label} version {actual} with minimum {min}")),
                },
            }
        }

        // Driver access mode: native vs virtual (D4); only evaluated if declared.
        if technology.supported_driver_access_modes.is_empty() {
            if device.kind == DeviceKind::Gpu && device.driver_access_mode == DriverAccessMode::Unknown {
                report.gate(
                    CompatibilityGate::DriverAccessMode,
                    GateStatus::Warning,
                    format!("device {} driver access mode (native/virtual) is unknown", device.id),
                );
            } else {
                report.gate(CompatibilityGate::DriverAccessMode, GateStatus::Passed, "technology does not restrict driver access mode");
            }
        } else if device.driver_access_mode == DriverAccessMode::Unknown {
            report.gate(CompatibilityGate::DriverAccessMode, GateStatus::Warning, format!("device {} driver access mode is unknown", device.id));
        } else if technology.supported_driver_access_modes.contains(&device.driver_access_mode) {
            report.gate(CompatibilityGate::DriverAccessMode, GateStatus::Passed, format!("driver access mode {:?} is supported", device.driver_access_mode));
        } else {
            return Ok(report.block(
                CompatibilityResult::Unsupported,
                CompatibilityGate::DriverAccessMode,
                format!("driver access mode {:?} is not supported by {}", device.driver_access_mode, technology.id),
            ));
        }

        // Model format gate.
        match requirements.model_format.as_deref() {
            None => report.gate(CompatibilityGate::ModelFormat, GateStatus::Passed, "no model format constraint"),
            Some(format) => {
                if technology.supported_model_formats.is_empty() {
                    report.gate(
                        CompatibilityGate::ModelFormat,
                        GateStatus::Warning,
                        format!("{} declares no supported model formats: {format} cannot be proven", technology.id),
                    );
                } else if technology.supported_model_formats.iter().any(|f| f.eq_ignore_ascii_case(format)) {
                    report.gate(CompatibilityGate::ModelFormat, GateStatus::Passed, format!("model format {format} supported"));
                } else {
                    return Ok(report.block(
                        CompatibilityResult::Unsupported,
                        CompatibilityGate::ModelFormat,
                        format!("model format {format} is not supported by {}", technology.id),
                    ));
                }
            }
        }

        // Quantization gate: only for a quantized model. An empty list is not "all".
        if let Some(scheme) = requirements.model_quantization.as_deref() {
            if technology.supported_quantizations.is_empty() {
                report.gate(
                    CompatibilityGate::ModelFormat,
                    GateStatus::Warning,
                    format!("{} declares no supported quantization schemes: {scheme} cannot be proven", technology.id),
                );
            } else if technology.supported_quantizations.iter().any(|q| q.eq_ignore_ascii_case(scheme)) {
                report.gate(CompatibilityGate::ModelFormat, GateStatus::Passed, format!("quantization {scheme} supported"));
            } else {
                return Ok(report.block(
                    CompatibilityResult::Unsupported,
                    CompatibilityGate::ModelFormat,
                    format!("quantization {scheme} is not supported by {}", technology.id),
                ));
            }
        }

        // Task capability: the backend must declare the task capability it claims to run.
        let capability = requirements.task.capability_id();
        if technology.supported_tasks.is_empty() {
            report.gate(
                CompatibilityGate::RequiredFeature,
                GateStatus::Warning,
                format!("{} declares no task capabilities: {capability} cannot be proven", technology.id),
            );
        } else if technology.supported_tasks.iter().any(|t| t == capability) {
            report.gate(CompatibilityGate::RequiredFeature, GateStatus::Passed, format!("task capability {capability} supported"));
        } else {
            return Ok(report.block(
                CompatibilityResult::Unsupported,
                CompatibilityGate::RequiredFeature,
                format!("task capability {capability} is not supported by {}", technology.id),
            ));
        }

        // Required functions gate.
        for (needed, tag) in [(requirements.needs_streaming, "streaming"), (requirements.needs_cancel, "cancel")] {
            if needed && !technology.supported_features.iter().any(|f| f.eq_ignore_ascii_case(tag)) {
                return Ok(report.block(
                    CompatibilityResult::Unsupported,
                    CompatibilityGate::RequiredFeature,
                    format!("required function {tag} is not supported by {}", technology.id),
                ));
            }
        }
        if !requirements.needs_streaming && !requirements.needs_cancel {
            report.gate(CompatibilityGate::RequiredFeature, GateStatus::Passed, "no additional feature constraint");
        } else {
            report.gate(CompatibilityGate::RequiredFeature, GateStatus::Passed, "required functions declared supported");
        }

        // Precision gate: check both backend declaration and hardware capability.
        match requirements.required_precision.as_deref() {
            None => report.gate(CompatibilityGate::Precision, GateStatus::Passed, "no precision constraint"),
            Some(precision) => {
                let eq = |value: &str| value.eq_ignore_ascii_case(precision);
                let backend_ok = if technology.supported_precisions.is_empty() { None } else { Some(technology.supported_precisions.iter().any(|p| eq(p))) };
                let device_ok =
                    if device.compute.supported_precisions.is_empty() { None } else { Some(device.compute.supported_precisions.iter().any(|p| eq(p))) };
                if backend_ok == Some(false) || device_ok == Some(false) {
                    return Ok(report.block(
                        CompatibilityResult::Unsupported,
                        CompatibilityGate::Precision,
                        format!("precision {precision} is not supported by technology/device"),
                    ));
                }
                if backend_ok.is_none() || device_ok.is_none() {
                    report.gate(CompatibilityGate::Precision, GateStatus::Warning, format!("precision {precision} support is not declared by every layer"));
                } else {
                    report.gate(CompatibilityGate::Precision, GateStatus::Passed, format!("precision {precision} supported"));
                }
            }
        }

        // Memory gates. Shared system memory is never counted as dedicated VRAM (§14.7).
        if let Some(need) = requirements.min_vram_bytes {
            match (device.memory.memory_model, device.memory.dedicated_vram_total_bytes) {
                (cfa4_ai_runtime_api::MemoryModel::SharedSystem, _) => {
                    return Ok(report.block(
                        CompatibilityResult::InsufficientResources,
                        CompatibilityGate::Memory,
                        format!("device {} has no dedicated VRAM; shared system memory does not satisfy {need} bytes of VRAM", device.id),
                    ));
                }
                (_, Some(total)) if total < need => {
                    return Ok(report.block(
                        CompatibilityResult::InsufficientResources,
                        CompatibilityGate::Memory,
                        format!("needs {need} bytes of VRAM, the device has {total}"),
                    ));
                }
                (_, Some(total)) => {
                    if let Some(available) = device.memory.dedicated_vram_available_bytes
                        && available < need
                    {
                        return Ok(report.block(
                            CompatibilityResult::InsufficientResources,
                            CompatibilityGate::Memory,
                            format!("needs {need} bytes of VRAM, the device currently has {available} available"),
                        ));
                    }
                    report.gate(CompatibilityGate::Memory, GateStatus::Passed, format!("VRAM requirement {need} fits in {total} bytes"));
                }
                (_, None) => report.gate(CompatibilityGate::Memory, GateStatus::Warning, format!("VRAM total is unknown: {need} bytes cannot be proven")),
            }
        }
        if let Some(need) = requirements.min_ram_bytes {
            match device.memory.total_ram_bytes {
                Some(total) if total < need => {
                    return Ok(report.block(
                        CompatibilityResult::InsufficientResources,
                        CompatibilityGate::Memory,
                        format!("needs {need} bytes of RAM, the system has {total}"),
                    ));
                }
                Some(total) => report.gate(CompatibilityGate::Memory, GateStatus::Passed, format!("RAM requirement {need} fits in {total} bytes")),
                None => report.gate(CompatibilityGate::Memory, GateStatus::Warning, format!("RAM total is unknown: {need} bytes cannot be proven")),
            }
        }
        if let Some(need) = requirements.min_shared_memory_bytes {
            let shared = device.memory.shared_system_memory_total_bytes.or(device.memory.total_ram_bytes);
            match shared {
                Some(total) if total < need => {
                    return Ok(report.block(
                        CompatibilityResult::InsufficientResources,
                        CompatibilityGate::Memory,
                        format!("needs {need} bytes of shared system memory, the system has {total}"),
                    ));
                }
                Some(total) => report.gate(CompatibilityGate::Memory, GateStatus::Passed, format!("shared memory requirement {need} fits in {total} bytes")),
                None => {
                    report.gate(CompatibilityGate::Memory, GateStatus::Warning, format!("shared system memory total is unknown: {need} bytes cannot be proven"))
                }
            }
        }
        if requirements.min_vram_bytes.is_none() && requirements.min_ram_bytes.is_none() && requirements.min_shared_memory_bytes.is_none() {
            report.gate(CompatibilityGate::Memory, GateStatus::Passed, "no explicit memory requirement");
        }

        // Validation evidence: matched strictly to version/build/device/driver/runtime/model.
        let context = ValidationContext {
            technology_id: technology.id.clone(),
            technology_version: technology.version.clone(),
            build_id: technology.build_id.clone(),
            device_id: Some(device.id.clone()),
            driver_version: device.driver_version.clone(),
            runtime_version: device.runtime_version.clone(),
            model_id: requirements.model_id.clone(),
            quantization: requirements.model_quantization.clone(),
        };
        let required_level = requirements.required_validation_level.unwrap_or(ValidationLevel::L3Functional);
        let evidence_pool = technology.validation_evidence.iter().chain(device.validation_evidence.iter());
        let mut matching_evidence: Option<&ValidationEvidence> = None;
        let mut matched_but_insufficient = false;
        for evidence in evidence_pool {
            if evidence_matches_context(evidence, &context) {
                if evidence.status.proves_device_validation() && evidence.level.at_least(required_level) {
                    matching_evidence = Some(evidence);
                    break;
                }
                matched_but_insufficient = true;
            }
        }
        if let Some(evidence) = matching_evidence {
            report.validation_level = Some(evidence.level);
            report.validation_evidence = Some(evidence.clone());
            report.gate(
                CompatibilityGate::ValidationEvidence,
                GateStatus::Passed,
                format!("matching validation evidence at {:?} ({:?})", evidence.level, evidence.status),
            );
        } else {
            let reason = if matched_but_insufficient {
                format!("matching evidence exists but is below required level {:?} or lacks device validation status", required_level)
            } else if technology.validation_evidence.is_empty() && device.validation_evidence.is_empty() {
                format!("no validation evidence is linked for {} on {}", technology.id, device.id)
            } else {
                format!(
                    "no validation evidence matches {} {} / device {} / driver {:?} / runtime {:?} / model {:?} / quantization {:?}",
                    technology.id,
                    technology.version,
                    device.id,
                    device.driver_version,
                    device.runtime_version,
                    requirements.model_id,
                    requirements.model_quantization
                )
            };
            report.gate(CompatibilityGate::ValidationEvidence, GateStatus::Warning, reason);
        }

        if report.has_blocked() {
            return Ok(report.finish(CompatibilityResult::Unsupported));
        }

        let validated = matching_evidence.is_some() && !report.has_unresolved_warning();
        let result = if validated { CompatibilityResult::Validated } else { CompatibilityResult::Experimental };
        if result == CompatibilityResult::Experimental || preferred_outside {
            report.wants_approval = true;
        }
        Ok(report.finish(result))
    }
}

fn preferred_device(requirements: &TaskRequirements, device_id: &str) -> bool {
    matches!(&requirements.user_device_selection, UserDeviceSelection::Preferred(ids) if ids.iter().any(|id| id == device_id))
}

fn report_suitability(report: &CompatibilityReport) -> u8 {
    if report.is_auto_selectable() {
        2
    } else if report.result == CompatibilityResult::Validated {
        1
    } else {
        0
    }
}

/// Precision for the plan: an explicit requirement is evaluated as-is; otherwise
/// pick a value declared by both technology and device. `None` means both
/// declared non-empty but disjoint precision sets.
fn select_precision(requirements: &TaskRequirements, technology: &TechnologyDescriptor, device: &DeviceProfile) -> Option<String> {
    if let Some(precision) = &requirements.required_precision {
        return Some(precision.clone());
    }
    let tech = &technology.supported_precisions;
    let dev = &device.compute.supported_precisions;
    if tech.is_empty() && dev.is_empty() {
        return Some("unknown".to_string());
    }
    if tech.is_empty() {
        return dev.first().cloned();
    }
    if dev.is_empty() {
        return tech.first().cloned();
    }
    tech.iter().find(|p| dev.iter().any(|d| d.eq_ignore_ascii_case(p))).cloned()
}

/// Stable tie-break key for equal-suitability candidates (plan §2.6
/// deterministic decision): no model-name logic, only technology identity and
/// stable device id.
fn candidate_key<'a>(technology: &'a TechnologyDescriptor, device: &'a DeviceProfile) -> (&'a str, &'a str, &'a str, &'a str) {
    (technology.id.as_str(), technology.version.as_str(), technology.build_id.as_deref().unwrap_or(""), device.id.as_str())
}

fn plan_identity(requirements: &TaskRequirements, technology: &TechnologyDescriptor, device: &DeviceProfile) -> String {
    let model = requirements.model_id.as_deref().unwrap_or("none");
    truncate_chars(&format!("plan-{}-{}-{}-{}-{}", technology.id, technology.version, device.id, requirements.task.capability_id(), model), 256)
}

fn selection_text(selection: &UserDeviceSelection) -> String {
    let join_ids = |ids: &[String]| {
        let mut sorted = ids.to_vec();
        sorted.sort();
        sorted.join(",")
    };
    match selection {
        UserDeviceSelection::Auto => "auto".to_owned(),
        UserDeviceSelection::Fixed(ids) => format!("fixed:{}", join_ids(ids)),
        UserDeviceSelection::Preferred(ids) => format!("preferred:{}", join_ids(ids)),
        UserDeviceSelection::Excluded(ids) => format!("excluded:{}", join_ids(ids)),
    }
}

fn roles_text(assignments: &[DeviceRoleAssignment]) -> String {
    let mut parts: Vec<String> = assignments.iter().map(|assignment| format!("{}={:?}", assignment.device_id, assignment.role)).collect();
    parts.sort();
    parts.join(",")
}

fn decision_inputs(requirements: &TaskRequirements, technology: &TechnologyDescriptor, device: &DeviceProfile) -> BTreeMap<String, String> {
    let mut inputs = BTreeMap::new();
    let opt_number = |value: Option<u64>| value.map_or_else(|| "none".to_owned(), |v| v.to_string());
    inputs.insert("task".to_owned(), requirements.task.capability_id().to_owned());
    inputs.insert("job_type".to_owned(), requirements.job_type.clone().unwrap_or_else(|| "unknown".to_owned()));
    inputs.insert("requires_gpu".to_owned(), requirements.requires_gpu.to_string());
    inputs.insert("min_vram_bytes".to_owned(), opt_number(requirements.min_vram_bytes));
    inputs.insert("min_ram_bytes".to_owned(), opt_number(requirements.min_ram_bytes));
    if let Some(b) = requirements.vram_breakdown {
        inputs.insert(
            "vram_breakdown".to_owned(),
            format!(
                "weights={},kv_cache={},expert_cache={},scratch={},context={},driver={}",
                opt_number(b.weights_bytes),
                opt_number(b.kv_cache_bytes),
                opt_number(b.expert_cache_bytes),
                opt_number(b.scratch_bytes),
                opt_number(b.context_bytes),
                opt_number(b.driver_bytes)
            ),
        );
    }
    inputs.insert("min_shared_memory_bytes".to_owned(), opt_number(requirements.min_shared_memory_bytes));
    inputs.insert("model_format".to_owned(), requirements.model_format.clone().unwrap_or_else(|| "none".to_owned()));
    inputs.insert("model_id".to_owned(), requirements.model_id.clone().unwrap_or_else(|| "none".to_owned()));
    inputs.insert("model_quantization".to_owned(), requirements.model_quantization.clone().unwrap_or_else(|| "none".to_owned()));
    inputs.insert("required_precision".to_owned(), requirements.required_precision.clone().unwrap_or_else(|| "none".to_owned()));
    inputs.insert("needs_streaming".to_owned(), requirements.needs_streaming.to_string());
    inputs.insert("needs_cancel".to_owned(), requirements.needs_cancel.to_string());
    inputs.insert("user_device_selection".to_owned(), selection_text(&requirements.user_device_selection));
    inputs.insert("role_assignments".to_owned(), roles_text(&requirements.role_assignments));
    inputs.insert(
        "required_validation_level".to_owned(),
        requirements.required_validation_level.map_or_else(|| "default_l3_functional".to_owned(), |level| format!("{level:?}")),
    );
    inputs.insert("allow_display_gpu_compute".to_owned(), requirements.allow_display_gpu_compute.to_string());
    inputs.insert("priority".to_owned(), requirements.priority.to_string());
    inputs.insert("technology".to_owned(), format!("{}@{}", technology.id, technology.version));
    inputs.insert("technology_build".to_owned(), technology.build_id.clone().unwrap_or_else(|| "none".to_owned()));
    inputs.insert("device_id".to_owned(), device.id.clone());
    inputs.insert("device_fingerprint".to_owned(), device_fingerprint(device));
    inputs.insert("driver_version".to_owned(), device.driver_version.clone().unwrap_or_else(|| "unknown".to_owned()));
    inputs
}

/// The approved rules that are about this candidate, in a fixed order.
fn matching_rules<'r>(rules: &'r GpuRuleSet, requirements: &TaskRequirements, technology: &TechnologyDescriptor, device: &DeviceProfile) -> Vec<&'r GpuRule> {
    let fingerprint = device_fingerprint(device);
    let name = format!("{}@{}", technology.id, technology.version);
    let model = requirements.model_id.as_deref();
    let mut matching: Vec<&GpuRule> = rules
        .rules
        .iter()
        .filter(|rule| match &rule.content {
            GpuRuleContent::Exclude { technology, device_fingerprint, model_id } => {
                *technology == name && *device_fingerprint == fingerprint && model_id.as_deref().is_none_or(|m| Some(m) == model)
            }
            GpuRuleContent::VramMargin { device_fingerprint, .. } => *device_fingerprint == fingerprint,
            GpuRuleContent::Prefer { model_id, device_fingerprint, technology } => {
                Some(model_id.as_str()) == model && *device_fingerprint == fingerprint && *technology == name
            }
        })
        .collect();
    matching.sort_by(|a, b| a.id.cmp(&b.id));
    matching
}

fn candidate_description(technology: &TechnologyDescriptor, device: &DeviceProfile, report: &CompatibilityReport, rank: u8) -> String {
    truncate_chars(&format!("{} {} on {}: {:?} (suitability {rank})", technology.id, technology.version, device.id, report.result), MAX_CANDIDATE_CHARS)
}

/// Best measured speed (decode tokens/s) and worst measured VRAM peak of one
/// technology on one device; `None` when no benchmark recorded it.
fn measured(benchmarks: &[BenchmarkRecord], technology: &TechnologyDescriptor, device: &DeviceProfile) -> (Option<u64>, Option<u64>) {
    let mut speed: Option<u64> = None;
    let mut vram: Option<u64> = None;
    for record in benchmarks.iter().filter(|b| b.technology_id == technology.id && b.device_id == device.id) {
        if let Some(value) = record.decode_tokens_per_sec {
            speed = Some(speed.map_or(value, |current| current.max(value)));
        }
        if let Some(value) = record.peak_vram_bytes {
            vram = Some(vram.map_or(value, |current| current.max(value)));
        }
    }
    (speed, vram)
}

fn precision_rank(precision: &str) -> u8 {
    match precision.to_ascii_lowercase().as_str() {
        "fp32" => 6,
        "bf16" => 5,
        "fp16" => 4,
        "fp8" => 3,
        "int8" => 2,
        "int4" => 1,
        _ => 0,
    }
}

/// `Some(true)` when the new candidate is better for the profile, `Some(false)`
/// when the current one is, `None` when the profile cannot tell them apart
/// (then the stable identity tie-break decides). A measured value always beats
/// an unmeasured one.
fn profile_prefers(
    profile: OptimizationProfile,
    benchmarks: &[BenchmarkRecord],
    new: (&TechnologyDescriptor, &DeviceProfile, &str),
    current: (&TechnologyDescriptor, &DeviceProfile, &str),
) -> Option<bool> {
    fn higher(a: Option<u64>, b: Option<u64>) -> Option<bool> {
        match (a, b) {
            (Some(x), Some(y)) if x != y => Some(x > y),
            (Some(_), None) => Some(true),
            (None, Some(_)) => Some(false),
            _ => None,
        }
    }
    let (new_speed, new_vram) = measured(benchmarks, new.0, new.1);
    let (cur_speed, cur_vram) = measured(benchmarks, current.0, current.1);
    let by_speed = || higher(new_speed, cur_speed);
    let by_vram = || higher(new_vram.map(|v| u64::MAX - v), cur_vram.map(|v| u64::MAX - v));
    match profile {
        OptimizationProfile::Quality => {
            let (a, b) = (precision_rank(new.2), precision_rank(current.2));
            (a != b).then_some(a > b)
        }
        OptimizationProfile::Performance => by_speed(),
        OptimizationProfile::MemoryEfficient => by_vram(),
        OptimizationProfile::Balanced => by_speed().or_else(by_vram),
    }
}

struct PlanningChoice<'a> {
    technology: &'a TechnologyDescriptor,
    device: &'a DeviceProfile,
    report: CompatibilityReport,
    precision: String,
    /// The declared need plus an approved margin.
    vram_budget_bytes: Option<u64>,
    by_rule: bool,
    /// Approved rules that matched this choice.
    applied: Vec<String>,
}

struct PlannedDecision<'a> {
    choice: PlanningChoice<'a>,
    /// Viable combinations that were evaluated but not chosen.
    alternatives: Vec<String>,
    /// Combinations that did not pass the mandatory gates, with the result.
    rejected: Vec<String>,
}

fn build_plan(requirements: &TaskRequirements, outcome: &PlannedDecision<'_>, devices: &[DeviceProfile], rules_version: u64) -> ExecutionPlan {
    let technology = outcome.choice.technology;
    let device = outcome.choice.device;
    let report = &outcome.choice.report;
    let precision = &outcome.choice.precision;
    let role = report.role.unwrap_or_else(|| device.effective_role());
    let quality_status = report.validation_evidence.as_ref().map(|evidence| evidence.status).unwrap_or(TechnologyStatus::Discovered);
    let fallback = devices
        .iter()
        .filter(|candidate| candidate.id != device.id && candidate.kind == DeviceKind::Cpu)
        .map(|cpu| FallbackPlan {
            backend_id: Some("cpu".into()),
            device_ids: vec![cpu.id.clone()],
            execution_mode: Some(ExecutionMode::GpuComputePlusCpuOffload),
            reason: "CPU fallback device discovered; requires separate capability evaluation".into(),
            requires_user_notice: true,
        })
        .next();
    let validation = report
        .validation_evidence
        .as_ref()
        .map(|evidence| format!("{:?} at {:?}", evidence.status, evidence.level))
        .unwrap_or_else(|| "no matching validation evidence (Experimental)".to_owned());
    let limitations = if technology.known_limitations.is_empty() { "none".to_owned() } else { technology.known_limitations.join("; ") };
    let gates =
        report.gates.iter().filter(|gate| gate.status != GateStatus::Passed).map(|gate| format!("{:?}={:?}", gate.gate, gate.status)).collect::<Vec<_>>();
    let gates_text = if gates.is_empty() { "all passed".to_owned() } else { gates.join(", ") };
    let alternatives = if outcome.alternatives.is_empty() { "none".to_owned() } else { outcome.alternatives.join("; ") };
    let rejected = if outcome.rejected.is_empty() { "none".to_owned() } else { outcome.rejected.join("; ") };
    let rationale = truncate_chars(
        &format!(
            "chosen {} {} on {} with precision {}: {:?}; role {:?}, display_protected={}; validation: {}; gates: {}; known limitations: {}; alternatives: [{}]; rejected: [{}]",
            technology.id,
            technology.version,
            device.id,
            precision,
            report.result,
            role,
            report.display_protected,
            validation,
            gates_text,
            limitations,
            alternatives,
            rejected
        ),
        MAX_RATIONALE_CHARS,
    );
    ExecutionPlan {
        schema_version: 1,
        // A plan changed by a rule is another plan than the one without it.
        plan_id: if outcome.choice.applied.is_empty() {
            plan_identity(requirements, technology, device)
        } else {
            truncate_chars(&format!("rules{rules_version}-{}", plan_identity(requirements, technology, device)), 256)
        },
        plan_version: 1,
        task_id: requirements.job_type.clone().unwrap_or_else(|| "unknown".to_string()),
        task_type: requirements.task.capability_id().to_string(),
        model_id: requirements.model_id.clone(),
        media_asset_ids: Vec::new(),
        backend_id: technology.id.clone(),
        backend_version: technology.version.clone(),
        backend_build_id: technology.build_id.clone(),
        selected_devices: vec![device.id.clone()],
        selected_device_roles: vec![SelectedDeviceRole { device_id: device.id.clone(), role, display_protected: report.display_protected }],
        display_protection_applied: report.display_protected,
        execution_mode: ExecutionMode::SingleDevice,
        kernel_selection: KernelSelection {
            kernel: format!("{}-{}", technology.backend_name(), precision),
            precision: precision.clone(),
            quantization: requirements.model_quantization.clone(),
        },
        vram_budget_bytes: outcome.choice.vram_budget_bytes,
        vram_breakdown: requirements.vram_breakdown,
        ram_budget_bytes: requirements.min_ram_bytes,
        pinned_ram_budget_bytes: device.memory.pinned_ram_limit_bytes,
        cache_policy: None,
        kv_cache_policy: None,
        cpu_threads: device.cpu.as_ref().and_then(|cpu| cpu.logical_threads),
        io_storage_strategy: IoStorageStrategy::default(),
        estimated_ttft_ms: None,
        estimated_throughput: Some(cfa4_ai_runtime_api::ThroughputEstimate {
            tokens_per_second: None,
            frames_per_second: None,
            bytes_per_second: None,
            confidence: EstimateConfidence::Unknown,
        }),
        estimated_total_ms: None,
        quality_status,
        fallback_plan: fallback,
        rationale,
        requires_user_approval: report.requires_user_approval,
    }
}

/// Default execution planner (plan §2.6, §6.1, §6.3, §8). It evaluates
/// candidates against devices with [`CapabilityCompatibilityEvaluator`],
/// prefers an auto-selectable validated combination, and falls back to an
/// explicitly approvable `Experimental` combination. It never silently selects
/// an unvalidated path. Every decision is reproducible for the same inputs and
/// policy; equal-suitability ties break on stable technology/device identity,
/// not on iteration order.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultExecutionPlanner;

impl DefaultExecutionPlanner {
    async fn plan_outcome<'a>(
        &self,
        requirements: &TaskRequirements,
        candidates: &'a [TechnologyDescriptor],
        devices: &'a [DeviceProfile],
        benchmarks: &[BenchmarkRecord],
        rules: &GpuRuleSet,
    ) -> Result<PlannedDecision<'a>, RuntimeError> {
        let evaluator = CapabilityCompatibilityEvaluator;
        let mut best: Option<PlanningChoice<'a>> = None;
        let mut viable: Vec<String> = Vec::new();
        let mut rejected: Vec<String> = Vec::new();

        for technology in candidates {
            for device in devices {
                let Some(precision) = select_precision(requirements, technology, device) else {
                    rejected.push(truncate_chars(
                        &format!("{} {} on {}: no precision supported by both technology and device", technology.id, technology.version, device.id),
                        MAX_CANDIDATE_CHARS,
                    ));
                    continue;
                };
                let mut candidate_requirements = requirements.clone();
                candidate_requirements.required_precision = Some(precision.clone());
                let applied = matching_rules(rules, requirements, technology, device);
                if let Some(rule) = applied.iter().find(|r| matches!(r.content, GpuRuleContent::Exclude { .. })) {
                    rejected.push(truncate_chars(
                        &format!("{} {} on {}: excluded by approved rule {}", technology.id, technology.version, device.id, rule.id),
                        MAX_CANDIDATE_CHARS,
                    ));
                    continue;
                }
                let margin = applied.iter().filter_map(|r| match r.content {
                    GpuRuleContent::VramMargin { margin_bytes, .. } => Some(margin_bytes),
                    _ => None,
                });
                // The known items never lower the declared need.
                let items = requirements.vram_breakdown.and_then(|b| b.known_total()).filter(|total| *total > 0);
                let need = requirements.min_vram_bytes.max(items);
                candidate_requirements.min_vram_bytes = need;
                // A margin only adds to a known need; an unknown need stays unknown.
                if let (Some(margin), Some(need)) = (margin.max(), need) {
                    candidate_requirements.min_vram_bytes = Some(need.saturating_add(margin));
                }
                let by_rule = applied.iter().any(|r| matches!(r.content, GpuRuleContent::Prefer { .. }));
                let applied: Vec<String> = applied.iter().map(|r| r.id.clone()).collect();
                let vram_budget_bytes = candidate_requirements.min_vram_bytes;
                let report = evaluator.evaluate(technology, Some(device), &candidate_requirements).await?;
                if !matches!(report.result, CompatibilityResult::Validated | CompatibilityResult::Experimental) {
                    rejected
                        .push(truncate_chars(&format!("{} {} on {}: {:?}", technology.id, technology.version, device.id, report.result), MAX_CANDIDATE_CHARS));
                    continue;
                }
                let rank = report_suitability(&report);
                viable.push(candidate_description(technology, device, &report, rank));
                let better = match &best {
                    None => true,
                    Some(current) => {
                        let current_rank = report_suitability(&current.report);
                        if rank != current_rank {
                            rank > current_rank
                        } else {
                            let preferred = preferred_device(requirements, &device.id);
                            let current_preferred = preferred_device(requirements, &current.device.id);
                            if preferred != current_preferred {
                                preferred
                            } else if by_rule != current.by_rule {
                                by_rule
                            } else if let Some(by_profile) = profile_prefers(
                                requirements.optimization_profile,
                                benchmarks,
                                (technology, device, &precision),
                                (current.technology, current.device, &current.precision),
                            ) {
                                by_profile
                            } else {
                                candidate_key(technology, device) < candidate_key(current.technology, current.device)
                            }
                        }
                    }
                };
                if better {
                    best = Some(PlanningChoice { technology, device, report, precision, vram_budget_bytes, by_rule, applied });
                }
            }
        }

        rejected.sort();
        rejected.dedup();
        let Some(choice) = best else {
            return Err(RuntimeError::ResourceRejected(truncate_chars(
                &format!("no compatible execution plan; rejected: {}", if rejected.is_empty() { "none".to_string() } else { rejected.join("; ") }),
                MAX_RATIONALE_CHARS,
            )));
        };
        let chosen = candidate_description(choice.technology, choice.device, &choice.report, report_suitability(&choice.report));
        let mut alternatives: Vec<String> = viable.into_iter().filter(|description| *description != chosen).collect();
        alternatives.sort();
        alternatives.dedup();
        alternatives.truncate(MAX_RECORDED_CANDIDATES);
        rejected.truncate(MAX_RECORDED_CANDIDATES);
        Ok(PlannedDecision { choice, alternatives, rejected })
    }

    /// Plan plus an auditable [`DecisionRecord`] (plan §2.6, §8; D9).
    ///
    /// The plan itself is deterministic for the same requirements, policy,
    /// candidates and devices. `decision_id` and `timestamp_ms` identify the
    /// immutable audit record and are supplied by the caller.
    pub async fn plan_with_decision(
        &self,
        requirements: &TaskRequirements,
        candidates: &[TechnologyDescriptor],
        devices: &[DeviceProfile],
        decision_id: impl Into<String>,
        timestamp_ms: u64,
    ) -> Result<(ExecutionPlan, DecisionRecord), RuntimeError> {
        self.plan_with_decision_measured(requirements, candidates, devices, &[], decision_id, timestamp_ms).await
    }

    /// Like [`Self::plan_with_decision`], with measured benchmarks that order
    /// the validated paths by the task's [`OptimizationProfile`]. Benchmarks
    /// never admit a path: only validated, in-tolerance candidates compete.
    pub async fn plan_with_decision_measured(
        &self,
        requirements: &TaskRequirements,
        candidates: &[TechnologyDescriptor],
        devices: &[DeviceProfile],
        benchmarks: &[BenchmarkRecord],
        decision_id: impl Into<String>,
        timestamp_ms: u64,
    ) -> Result<(ExecutionPlan, DecisionRecord), RuntimeError> {
        self.plan_with_decision_ruled(requirements, candidates, devices, benchmarks, &GpuRuleSet::default(), decision_id, timestamp_ms).await
    }

    /// Like [`Self::plan_with_decision_measured`], under the approved rules. The rule-set version
    /// and the rules that applied are inputs of the record.
    #[allow(clippy::too_many_arguments)]
    pub async fn plan_with_decision_ruled(
        &self,
        requirements: &TaskRequirements,
        candidates: &[TechnologyDescriptor],
        devices: &[DeviceProfile],
        benchmarks: &[BenchmarkRecord],
        rules: &GpuRuleSet,
        decision_id: impl Into<String>,
        timestamp_ms: u64,
    ) -> Result<(ExecutionPlan, DecisionRecord), RuntimeError> {
        let outcome = self.plan_outcome(requirements, candidates, devices, benchmarks, rules).await?;
        let plan = build_plan(requirements, &outcome, devices, rules.version);
        let mut rejected_candidates: Vec<String> = outcome.alternatives.iter().chain(outcome.rejected.iter()).cloned().collect();
        rejected_candidates.sort();
        rejected_candidates.dedup();
        rejected_candidates.truncate(MAX_RECORDED_CANDIDATES);
        let choice = &outcome.choice;
        let mut inputs = decision_inputs(requirements, choice.technology, choice.device);
        inputs.insert("precision".to_owned(), choice.precision.clone());
        inputs.insert("gpu_rules_version".to_owned(), rules.version.to_string());
        if !choice.applied.is_empty() {
            inputs.insert("gpu_rules_applied".to_owned(), truncate_chars(&choice.applied.join(","), 256));
        }
        let record = DecisionRecord {
            decision_id: decision_id.into(),
            plan_id: plan.plan_id.clone(),
            inputs,
            chosen_backend: format!("{}@{}", plan.backend_id, plan.backend_version),
            rejected_candidates,
            rationale: plan.rationale.clone(),
            timestamp_ms,
        };
        Ok((plan, record))
    }
}

#[async_trait]
impl ExecutionPlanner for DefaultExecutionPlanner {
    async fn plan(
        &self,
        requirements: &TaskRequirements,
        candidates: &[TechnologyDescriptor],
        devices: &[DeviceProfile],
    ) -> Result<ExecutionPlan, RuntimeError> {
        let outcome = self.plan_outcome(requirements, candidates, devices, &[], &GpuRuleSet::default()).await?;
        Ok(build_plan(requirements, &outcome, devices, 0))
    }
}

trait BackendName {
    fn backend_name(&self) -> &str;
}

impl BackendName for TechnologyDescriptor {
    fn backend_name(&self) -> &str {
        match &self.backend {
            BackendKind::Cpu => "cpu",
            BackendKind::Cuda => "cuda",
            BackendKind::Vulkan => "vulkan",
            BackendKind::Rocm => "rocm",
            BackendKind::Metal => "metal",
            BackendKind::Other { name } => name.as_str(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cfa4_ai_runtime_api::{
        BenchmarkRecord, ComputeCapability, GpuArchitecture, InferenceTask, MemoryModel, MemoryProfile, TechnologyBlocker, TopologyProfile, Vendor,
    };

    pub(super) fn gpu(model: &str, vendor: Vendor, major: u8, minor: u8) -> DeviceProfile {
        let mut profile = DeviceProfile::empty(format!("gpu:uuid:{model}"), DeviceKind::Gpu, vendor, model.to_string());
        profile.compute = ComputeCapability {
            architecture: GpuArchitecture::NvidiaSm { major, minor },
            supported_precisions: vec!["fp32".into(), "fp16".into(), "bf16".into(), "int8".into()],
            tensor_cores: true,
            ray_tracing: true,
        };
        profile.memory = MemoryProfile {
            memory_model: MemoryModel::Dedicated,
            dedicated_vram_total_bytes: Some(16 << 30),
            dedicated_vram_available_bytes: Some(12 << 30),
            shared_system_memory_total_bytes: None,
            shared_system_memory_available_bytes: None,
            total_ram_bytes: Some(64 << 30),
            available_ram_bytes: Some(48 << 30),
            swap_total_bytes: None,
            swap_free_bytes: None,
            pinned_ram_limit_bytes: Some(8 << 30),
            storage_read_bytes_per_sec: None,
        };
        profile.topology = TopologyProfile {
            pci_bus_id: Some("0000:07:00.0".into()),
            numa_node: Some(0),
            peer_to_peer_supported: Some(false),
            nvlink: false,
            display_attached: false,
            display_attached_known: true,
        };
        profile.driver_version = Some("620.73.04".into());
        profile.runtime_version = Some("13.4".into());
        profile.driver_access_mode = DriverAccessMode::Native;
        profile.supported_backends = vec![BackendKind::Cuda, BackendKind::Vulkan];
        profile
    }

    pub(super) fn descriptor(architectures: Vec<GpuArchitecture>) -> TechnologyDescriptor {
        TechnologyDescriptor {
            id: "amperite".into(),
            name: "Amperite".into(),
            version: "0.1".into(),
            build_id: Some("build-1".into()),
            backend: BackendKind::Cuda,
            role: ComponentRole::Engine,
            supported_architectures: architectures,
            supported_model_formats: vec!["basalt".into()],
            supported_quantizations: vec!["q4".into(), "q8".into()],
            supported_tasks: vec!["text_generation".into()],
            supported_features: vec!["streaming".into(), "cancel".into()],
            supported_precisions: vec!["fp32".into(), "fp16".into(), "bf16".into(), "int8".into()],
            min_driver_version: Some("615.71".into()),
            min_runtime_version: Some("13.0".into()),
            supported_driver_access_modes: vec![DriverAccessMode::Native],
            license: Some("MIT".into()),
            blocker: None,
            known_limitations: Vec::new(),
            validation_evidence: Vec::new(),
        }
    }

    pub(super) fn requirements(min_vram_bytes: Option<u64>) -> TaskRequirements {
        TaskRequirements {
            task: InferenceTask::TextGeneration,
            job_type: Some("llm".into()),
            requires_gpu: true,
            min_vram_bytes,
            vram_breakdown: None,
            min_ram_bytes: None,
            min_shared_memory_bytes: None,
            model_format: Some("basalt".into()),
            model_id: Some("model-a".into()),
            model_quantization: Some("Q4".into()),
            required_precision: None,
            needs_streaming: true,
            needs_cancel: false,
            user_device_selection: UserDeviceSelection::Auto,
            role_assignments: Vec::new(),
            required_validation_level: Some(ValidationLevel::L3Functional),
            allow_display_gpu_compute: false,
            priority: 0,
            optimization_profile: OptimizationProfile::default(),
        }
    }

    fn blocker(kind: BlockerKind, reason: &str) -> TechnologyBlocker {
        TechnologyBlocker { kind, reason: reason.into(), evidence: vec!["audit §3.4".into()] }
    }

    pub(super) fn sm86() -> Vec<GpuArchitecture> {
        vec![GpuArchitecture::NvidiaSm { major: 8, minor: 6 }]
    }

    pub(super) fn evidence(device: &DeviceProfile) -> ValidationEvidence {
        ValidationEvidence {
            technology_id: "amperite".into(),
            technology_version: "0.1".into(),
            build_id: Some("build-1".into()),
            device_id: Some(device.id.clone()),
            driver_version: Some("620.73.04".into()),
            runtime_version: Some("13.4".into()),
            model_id: Some("model-a".into()),
            quantization: Some("Q4".into()),
            level: ValidationLevel::L3Functional,
            status: TechnologyStatus::FunctionValidated,
            verified_at_ms: Some(1),
            notes: Vec::new(),
        }
    }

    async fn evaluate(tech: &TechnologyDescriptor, device: Option<&DeviceProfile>, req: &TaskRequirements) -> CompatibilityReport {
        CapabilityCompatibilityEvaluator.evaluate(tech, device, req).await.unwrap()
    }

    #[test]
    fn version_comparison_handles_short_and_bad_input() {
        assert_eq!(version_at_least("620.73.04", "615.71"), Some(true));
        assert_eq!(version_at_least("615.71", "615.71.0"), Some(true));
        assert_eq!(version_at_least("610.9", "615.71"), Some(false));
        assert_eq!(version_at_least("12", "12.1"), Some(false));
        assert_eq!(version_at_least("unknown", "12.1"), None);
        assert_eq!(version_at_least("12.x", "12.1"), None);
    }

    #[tokio::test]
    async fn no_model_name_allowlist_a1000_and_non_reference_nvidia_are_evaluated_by_capability() {
        let a1000 = gpu("NVIDIA RTX A1000", Vendor::Nvidia, 8, 6);
        let mut small = a1000.clone();
        small.memory.dedicated_vram_total_bytes = Some(8 << 30);
        small.memory.dedicated_vram_available_bytes = Some(6 << 30);
        let report = evaluate(&descriptor(sm86()), Some(&small), &requirements(Some(4 << 30))).await;
        assert_eq!(report.result, CompatibilityResult::Experimental, "no evidence: Experimental, not model-name blocked");
        assert!(report.requires_user_approval);

        let rtx_4080 = gpu("NVIDIA GeForce RTX 4080", Vendor::Nvidia, 8, 9);
        let mut tech = descriptor(vec![GpuArchitecture::NvidiaSm { major: 8, minor: 9 }]);
        tech.validation_evidence.push(evidence(&rtx_4080));
        let report = evaluate(&tech, Some(&rtx_4080), &requirements(Some(8 << 30))).await;
        assert_eq!(report.result, CompatibilityResult::Validated, "validated capability combination is auto-selectable");
        assert!(report.is_auto_selectable());
    }

    #[tokio::test]
    async fn non_sm86_ampere_is_unsupported_without_model_name_logic() {
        let sm80 = gpu("NVIDIA A100", Vendor::Nvidia, 8, 0);
        let report = evaluate(&descriptor(sm86()), Some(&sm80), &requirements(None)).await;
        assert_eq!(report.result, CompatibilityResult::Unsupported);
        assert!(report.reasons.iter().any(|r| r.contains("not supported by amperite")));
    }

    #[tokio::test]
    async fn validation_evidence_validates_only_the_exact_combination() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let mut tech = descriptor(sm86());
        tech.validation_evidence.push(evidence(&a4000));
        let report = evaluate(&tech, Some(&a4000), &requirements(Some(8 << 30))).await;
        assert_eq!(report.result, CompatibilityResult::Validated);
        assert_eq!(report.validation_level, Some(ValidationLevel::L3Functional));
        assert!(report.validation_evidence.is_some());
        assert!(report.is_auto_selectable());

        // Different model cannot borrow evidence.
        let mut req = requirements(Some(8 << 30));
        req.model_id = Some("model-b".into());
        let report = evaluate(&tech, Some(&a4000), &req).await;
        assert_eq!(report.result, CompatibilityResult::Experimental);
        assert!(report.requires_user_approval);

        // Another or a missing quantization scheme cannot borrow evidence.
        for scheme in [Some("Q8".to_string()), None] {
            let mut req = requirements(Some(8 << 30));
            req.model_quantization = scheme;
            let report = evaluate(&tech, Some(&a4000), &req).await;
            assert_eq!(report.result, CompatibilityResult::Experimental);
            assert!(report.requires_user_approval);
        }

        // Different driver cannot borrow evidence.
        let mut other_driver = a4000.clone();
        other_driver.driver_version = Some("620.80.00".into());
        let report = evaluate(&tech, Some(&other_driver), &requirements(Some(8 << 30))).await;
        assert_eq!(report.result, CompatibilityResult::Experimental);

        // BuildValidated status is not device validation.
        let mut build_only = evidence(&a4000);
        build_only.status = TechnologyStatus::BuildValidated;
        build_only.level = ValidationLevel::L1Build;
        let mut tech = descriptor(sm86());
        tech.validation_evidence.push(build_only);
        let report = evaluate(&tech, Some(&a4000), &requirements(Some(8 << 30))).await;
        assert_eq!(report.result, CompatibilityResult::Experimental);
    }

    #[tokio::test]
    async fn the_quantization_list_is_checked_only_for_a_quantized_model() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let quantized = |scheme: &str| {
            let mut req = requirements(None);
            req.model_quantization = Some(scheme.to_owned());
            req
        };
        let gate_reason = |report: &CompatibilityReport, status: GateStatus| {
            report.gates.iter().any(|g| g.gate == CompatibilityGate::ModelFormat && g.status == status && g.reason.contains("quantization"))
        };

        let mut tech = descriptor(sm86());
        tech.supported_quantizations = Vec::new();
        let report = evaluate(&tech, Some(&a4000), &quantized("Q4")).await;
        assert!(gate_reason(&report, GateStatus::Warning), "an undeclared list is not `all`");
        assert_ne!(report.result, CompatibilityResult::Unsupported);

        tech.supported_quantizations = vec!["q4".into()];
        let report = evaluate(&tech, Some(&a4000), &quantized("Q4")).await;
        assert!(gate_reason(&report, GateStatus::Passed));

        let report = evaluate(&tech, Some(&a4000), &quantized("Q8")).await;
        assert_eq!(report.result, CompatibilityResult::Unsupported);

        let mut plain = requirements(None);
        plain.model_quantization = None;
        let report = evaluate(&tech, Some(&a4000), &plain).await;
        assert!(!report.gates.iter().any(|g| g.reason.contains("quantization")));
    }

    #[tokio::test]
    async fn driver_runtime_and_access_mode_classification() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let tech = descriptor(sm86());

        let mut old = a4000.clone();
        old.driver_version = Some("610.9".into());
        assert_eq!(evaluate(&tech, Some(&old), &requirements(None)).await.result, CompatibilityResult::MissingDependency);

        let mut no_driver = a4000.clone();
        no_driver.driver_version = None;
        assert_eq!(evaluate(&tech, Some(&no_driver), &requirements(None)).await.result, CompatibilityResult::MissingDependency);

        let mut no_runtime = a4000.clone();
        no_runtime.runtime_version = None;
        assert_eq!(evaluate(&tech, Some(&no_runtime), &requirements(None)).await.result, CompatibilityResult::MissingDependency);

        let mut odd = a4000.clone();
        odd.driver_version = Some("unknown".into());
        assert_eq!(evaluate(&tech, Some(&odd), &requirements(None)).await.result, CompatibilityResult::Experimental);

        let mut virtual_gpu = a4000.clone();
        virtual_gpu.driver_access_mode = DriverAccessMode::Virtual;
        let report = evaluate(&tech, Some(&virtual_gpu), &requirements(None)).await;
        assert_eq!(report.result, CompatibilityResult::Unsupported);
        assert!(report.reasons.iter().any(|r| r.contains("driver access mode")));

        let mut unknown_access = a4000.clone();
        unknown_access.driver_access_mode = DriverAccessMode::Unknown;
        assert_eq!(evaluate(&tech, Some(&unknown_access), &requirements(None)).await.result, CompatibilityResult::Experimental);

        let mut no_min_tech = descriptor(sm86());
        no_min_tech.min_driver_version = None;
        no_min_tech.min_runtime_version = None;
        no_min_tech.validation_evidence.push(evidence(&a4000));
        let report = evaluate(&no_min_tech, Some(&a4000), &requirements(None)).await;
        assert_eq!(report.result, CompatibilityResult::Validated, "known versions need no minimum");

        let mut unknown_versions = a4000.clone();
        unknown_versions.driver_version = None;
        unknown_versions.runtime_version = None;
        let mut unknown_evidence = evidence(&unknown_versions);
        unknown_evidence.driver_version = None;
        unknown_evidence.runtime_version = None;
        let mut no_min_unknown = no_min_tech.clone();
        no_min_unknown.validation_evidence = vec![unknown_evidence];
        let report = evaluate(&no_min_unknown, Some(&unknown_versions), &requirements(None)).await;
        assert_eq!(report.result, CompatibilityResult::Experimental, "unknown version without minimum stays unvalidated");
        assert!(report.gates.iter().any(|g| g.gate == CompatibilityGate::Driver && g.status == GateStatus::Warning));
        assert!(report.gates.iter().any(|g| g.gate == CompatibilityGate::Runtime && g.status == GateStatus::Warning));
    }

    #[tokio::test]
    async fn display_gpu_is_protected_and_needs_explicit_approval() {
        let mut a1000 = gpu("NVIDIA RTX A1000", Vendor::Nvidia, 8, 6);
        a1000.topology.display_attached = true;
        a1000.topology.display_attached_known = true;
        let tech = descriptor(sm86());

        let report = evaluate(&tech, Some(&a1000), &requirements(None)).await;
        assert_eq!(report.result, CompatibilityResult::Unsupported);
        assert!(report.display_protected);
        assert!(report.reasons.iter().any(|r| r.contains("display-protected")));

        let mut approved = requirements(None);
        approved.allow_display_gpu_compute = true;
        let report = evaluate(&tech, Some(&a1000), &approved).await;
        assert_eq!(report.result, CompatibilityResult::Experimental, "approved display compute is explicit but unvalidated");

        let mut compute_role = a1000.clone();
        compute_role.topology.display_attached = false;
        let mut role_req = requirements(None);
        role_req.role_assignments = vec![DeviceRoleAssignment { device_id: compute_role.id.clone(), role: GpuRole::Display }];
        let report = evaluate(&tech, Some(&compute_role), &role_req).await;
        assert_eq!(report.result, CompatibilityResult::Unsupported, "explicit Display role protects the GPU");

        let mut no_gpu_requirement = requirements(None);
        no_gpu_requirement.requires_gpu = false;
        let report = evaluate(&tech, Some(&a1000), &no_gpu_requirement).await;
        assert_eq!(report.result, CompatibilityResult::Unsupported, "display protection does not depend on requires_gpu");
        assert!(report.reasons.iter().any(|r| r.contains("display-protected")));
        no_gpu_requirement.allow_display_gpu_compute = true;
        let report = evaluate(&tech, Some(&a1000), &no_gpu_requirement).await;
        assert_eq!(report.result, CompatibilityResult::Experimental);
    }

    #[tokio::test]
    async fn user_selection_honours_excluded_fixed_and_preferred() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let id = a4000.id.clone();
        let mut tech = descriptor(sm86());
        tech.validation_evidence.push(evidence(&a4000));

        let mut excluded = requirements(None);
        excluded.user_device_selection = UserDeviceSelection::Excluded(vec![id.clone()]);
        assert_eq!(evaluate(&tech, Some(&a4000), &excluded).await.result, CompatibilityResult::ExcludedByUser);

        let mut fixed_other = requirements(None);
        fixed_other.user_device_selection = UserDeviceSelection::Fixed(vec!["gpu:other".into()]);
        assert_eq!(evaluate(&tech, Some(&a4000), &fixed_other).await.result, CompatibilityResult::ExcludedByUser);

        let mut fixed_this = requirements(None);
        fixed_this.user_device_selection = UserDeviceSelection::Fixed(vec![id.clone()]);
        assert_eq!(evaluate(&tech, Some(&a4000), &fixed_this).await.result, CompatibilityResult::Validated);

        let mut preferred_other = requirements(None);
        preferred_other.user_device_selection = UserDeviceSelection::Preferred(vec!["gpu:other".into()]);
        let report = evaluate(&tech, Some(&a4000), &preferred_other).await;
        assert_eq!(report.result, CompatibilityResult::Validated);
        assert!(report.requires_user_approval);
        assert!(!report.is_auto_selectable());

        let mut excluded_role = requirements(None);
        excluded_role.role_assignments = vec![DeviceRoleAssignment { device_id: id, role: GpuRole::Excluded }];
        assert_eq!(evaluate(&tech, Some(&a4000), &excluded_role).await.result, CompatibilityResult::ExcludedByUser);
    }

    #[tokio::test]
    async fn memory_rules_keep_shared_memory_out_of_vram_and_classify_shortage() {
        let tech = descriptor(sm86());
        let mut intel = gpu("Intel Graphics", Vendor::Intel, 0, 0);
        intel.supported_backends = vec![BackendKind::Vulkan, BackendKind::Other { name: "level_zero".into() }];
        intel.compute.architecture = GpuArchitecture::IntelXe { generation: "Xe".into() };
        intel.memory.memory_model = MemoryModel::SharedSystem;
        intel.memory.dedicated_vram_total_bytes = None;
        intel.memory.dedicated_vram_available_bytes = None;
        intel.memory.shared_system_memory_total_bytes = Some(32 << 30);
        intel.memory.shared_system_memory_available_bytes = Some(24 << 30);

        let mut intel_tech = descriptor(vec![GpuArchitecture::IntelXe { generation: "Xe".into() }]);
        intel_tech.backend = BackendKind::Other { name: "level_zero".into() };
        intel_tech.supported_architectures = vec![GpuArchitecture::IntelXe { generation: "Xe".into() }];
        intel_tech.min_driver_version = None;
        intel_tech.min_runtime_version = None;
        intel_tech.supported_driver_access_modes.clear();
        intel_tech.supported_tasks.push("text_generation".into());

        let report = evaluate(&intel_tech, Some(&intel), &requirements(Some(4 << 30))).await;
        assert_eq!(report.result, CompatibilityResult::InsufficientResources, "shared memory never counts as dedicated VRAM");

        let mut req = requirements(None);
        req.min_shared_memory_bytes = Some(8 << 30);
        let report = evaluate(&intel_tech, Some(&intel), &req).await;
        assert_eq!(report.result, CompatibilityResult::Experimental);

        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        assert_eq!(evaluate(&tech, Some(&a4000), &requirements(Some(32 << 30))).await.result, CompatibilityResult::InsufficientResources);
        let mut small_ram = requirements(None);
        small_ram.min_ram_bytes = Some(256 << 30);
        assert_eq!(evaluate(&tech, Some(&a4000), &small_ram).await.result, CompatibilityResult::InsufficientResources);

        let mut unknown_vram = a4000.clone();
        unknown_vram.memory.memory_model = MemoryModel::Unknown;
        unknown_vram.memory.dedicated_vram_total_bytes = None;
        assert_eq!(evaluate(&tech, Some(&unknown_vram), &requirements(Some(8 << 30))).await.result, CompatibilityResult::Experimental);
    }

    #[tokio::test]
    async fn license_blocked_and_unavailable_devices_are_classified() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let tech = descriptor(sm86());

        let mut no_license = descriptor(sm86());
        no_license.license = None;
        assert_eq!(evaluate(&no_license, Some(&a4000), &requirements(None)).await.result, CompatibilityResult::BlockedLicense);

        let mut blocked = descriptor(sm86());
        blocked.blocker = Some(blocker(BlockerKind::Security, "policy blocks this binary"));
        assert_eq!(evaluate(&blocked, Some(&a4000), &requirements(None)).await.result, CompatibilityResult::BlockedSecurity);
        // The kind decides, not the wording of the reason.
        blocked.blocker = Some(blocker(BlockerKind::Safety, "license-independent hazard"));
        assert_eq!(evaluate(&blocked, Some(&a4000), &requirements(None)).await.result, CompatibilityResult::BlockedSecurity);
        blocked.blocker = Some(blocker(BlockerKind::License, ""));
        assert_eq!(evaluate(&blocked, Some(&a4000), &requirements(None)).await.result, CompatibilityResult::BlockedLicense);

        for role in [ComponentRole::Library, ComponentRole::CachePolicy, ComponentRole::Reference] {
            let mut not_engine = descriptor(sm86());
            not_engine.role = role;
            not_engine.validation_evidence.push(evidence(&a4000));
            let report = evaluate(&not_engine, Some(&a4000), &requirements(None)).await;
            assert_eq!(report.result, CompatibilityResult::Unsupported, "{role:?} cannot run a task");
            assert!(!report.is_auto_selectable());
        }

        let mut unavailable = a4000.clone();
        unavailable.is_available = false;
        assert_eq!(evaluate(&tech, Some(&unavailable), &requirements(None)).await.result, CompatibilityResult::DeviceUnavailable);

        assert_eq!(evaluate(&tech, None, &requirements(None)).await.result, CompatibilityResult::Unsupported);
    }

    #[tokio::test]
    async fn format_feature_precision_and_architecture_gates() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let tech = descriptor(sm86());

        let mut wrong_format = requirements(None);
        wrong_format.model_format = Some("safetensors".into());
        assert_eq!(evaluate(&tech, Some(&a4000), &wrong_format).await.result, CompatibilityResult::Unsupported);

        let mut upper = requirements(None);
        upper.model_format = Some("BASALT".into());
        assert_eq!(evaluate(&tech, Some(&a4000), &upper).await.result, CompatibilityResult::Experimental);

        let mut no_features = descriptor(sm86());
        no_features.supported_features = vec!["streaming".into()];
        let mut needs_cancel = requirements(None);
        needs_cancel.needs_cancel = true;
        assert_eq!(evaluate(&no_features, Some(&a4000), &needs_cancel).await.result, CompatibilityResult::Unsupported);

        let mut needs_fp8 = requirements(None);
        needs_fp8.required_precision = Some("fp8".into());
        assert_eq!(evaluate(&tech, Some(&a4000), &needs_fp8).await.result, CompatibilityResult::Unsupported);

        let other_arch = descriptor(vec![GpuArchitecture::NvidiaSm { major: 9, minor: 0 }]);
        assert_eq!(evaluate(&other_arch, Some(&a4000), &requirements(None)).await.result, CompatibilityResult::Unsupported);
    }

    #[tokio::test]
    async fn planner_prefers_validated_and_retains_approval_for_experimental() {
        let mut a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        a4000.kind = DeviceKind::Gpu;
        let cpu = DeviceProfile::empty("cpu:0".into(), DeviceKind::Cpu, Vendor::Intel, "CPU".into());
        let mut tech = descriptor(sm86());
        tech.validation_evidence.push(evidence(&a4000));
        let req = requirements(Some(8 << 30));

        let plan = DefaultExecutionPlanner.plan(&req, std::slice::from_ref(&tech), std::slice::from_ref(&a4000)).await.unwrap();
        assert_eq!(plan.backend_id, "amperite");
        assert_eq!(plan.selected_devices, vec![a4000.id.clone()]);
        assert_eq!(plan.execution_mode, ExecutionMode::SingleDevice);
        assert!(!plan.requires_user_approval);
        assert_eq!(plan.quality_status, TechnologyStatus::FunctionValidated);
        assert_eq!(plan.selected_device_roles[0].role, GpuRole::Compute);

        let mut unvalidated = tech;
        unvalidated.validation_evidence.clear();
        let plan = DefaultExecutionPlanner.plan(&req, std::slice::from_ref(&unvalidated), &[a4000.clone(), cpu.clone()]).await.unwrap();
        assert!(plan.requires_user_approval);
        assert!(plan.fallback_plan.is_some(), "CPU fallback is offered with a user notice");
        assert!(plan.fallback_plan.as_ref().is_some_and(|f| f.requires_user_notice));
    }

    #[tokio::test]
    async fn planner_selects_shared_precision_and_rejects_disjoint_declarations() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let mut tech = descriptor(sm86());
        tech.supported_precisions = vec!["fp8".into(), "fp16".into()];
        let req = requirements(None);

        let plan = DefaultExecutionPlanner.plan(&req, std::slice::from_ref(&tech), std::slice::from_ref(&a4000)).await.unwrap();
        assert_eq!(plan.kernel_selection.precision, "fp16", "sm_86 profile supports fp16, not fp8");

        let mut disjoint = tech;
        disjoint.supported_precisions = vec!["fp8".into()];
        let error = DefaultExecutionPlanner.plan(&req, std::slice::from_ref(&disjoint), std::slice::from_ref(&a4000)).await.unwrap_err();
        assert!(matches!(error, RuntimeError::ResourceRejected(_)), "no shared precision yields no plan");
    }

    #[tokio::test]
    async fn planner_prefers_listed_device_on_equal_suitability() {
        let a = gpu("GPU-A", Vendor::Nvidia, 8, 6);
        let b = gpu("GPU-B", Vendor::Nvidia, 8, 6);
        let tech = descriptor(sm86());
        let mut req = requirements(None);
        req.user_device_selection = UserDeviceSelection::Preferred(vec![a.id.clone()]);

        for order in [vec![b.clone(), a.clone()], vec![a.clone(), b.clone()]] {
            let plan = DefaultExecutionPlanner.plan(&req, std::slice::from_ref(&tech), &order).await.unwrap();
            assert_eq!(plan.selected_devices, vec![a.id.clone()], "preferred device wins independent of evaluation order");
            assert!(plan.requires_user_approval, "Experimental result keeps its approval flag");
        }
    }

    #[tokio::test]
    async fn planner_is_deterministic_for_equal_suitability_and_input_order() {
        let a = gpu("GPU-A", Vendor::Nvidia, 8, 6);
        let b = gpu("GPU-B", Vendor::Nvidia, 8, 6);
        let tech = descriptor(sm86());
        let req = requirements(None);

        let plan_ab = DefaultExecutionPlanner.plan(&req, std::slice::from_ref(&tech), &[a.clone(), b.clone()]).await.unwrap();
        let plan_ba = DefaultExecutionPlanner.plan(&req, std::slice::from_ref(&tech), &[b.clone(), a.clone()]).await.unwrap();
        assert_eq!(plan_ab, plan_ba, "same inputs and policy produce the same plan independent of input order");
        assert_eq!(plan_ab.selected_devices, vec!["gpu:uuid:GPU-A".to_owned()], "stable tie-break on device id");
        assert!(plan_ab.requires_user_approval, "unvalidated combination still needs approval");

        let (first_plan, first_record) =
            DefaultExecutionPlanner.plan_with_decision(&req, std::slice::from_ref(&tech), &[a.clone(), b.clone()], "d-1", 1_700_000_000_000).await.unwrap();
        let (again_plan, again_record) =
            DefaultExecutionPlanner.plan_with_decision(&req, std::slice::from_ref(&tech), &[b.clone(), a.clone()], "d-1", 1_700_000_000_000).await.unwrap();
        assert_eq!(first_plan, plan_ab);
        assert_eq!(first_plan, again_plan);
        assert_eq!(first_record, again_record);
    }

    #[tokio::test]
    async fn planner_never_auto_selects_an_unvalidated_component_over_a_validated_one() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let experimental = descriptor(sm86());
        let mut validated = descriptor(sm86());
        validated.id = "zz-validated".into();
        validated.validation_evidence.push(ValidationEvidence { technology_id: "zz-validated".into(), ..evidence(&a4000) });
        let req = requirements(Some(8 << 30));

        for candidates in [vec![experimental.clone(), validated.clone()], vec![validated.clone(), experimental.clone()]] {
            let plan = DefaultExecutionPlanner.plan(&req, &candidates, std::slice::from_ref(&a4000)).await.unwrap();
            assert_eq!(plan.backend_id, "zz-validated");
            assert!(!plan.requires_user_approval);
            assert_eq!(plan.quality_status, TechnologyStatus::FunctionValidated);
        }

        let plan = DefaultExecutionPlanner.plan(&req, std::slice::from_ref(&experimental), std::slice::from_ref(&a4000)).await.unwrap();
        assert_eq!(plan.backend_id, "amperite");
        assert!(plan.requires_user_approval, "the only remaining candidate is Experimental and needs approval");
    }

    #[tokio::test]
    async fn planner_bounds_hostile_candidate_text_in_the_plan_and_decision_record() {
        let mut device = gpu("normal", Vendor::Nvidia, 8, 6);
        device.id = format!("gpu:uuid:{}", "d".repeat(10_000));
        let mut tech = descriptor(sm86());
        tech.id = "t".repeat(10_000);
        let req = requirements(None);
        let (plan, record) =
            DefaultExecutionPlanner.plan_with_decision(&req, std::slice::from_ref(&tech), std::slice::from_ref(&device), "decision-hostile", 1).await.unwrap();
        assert!(plan.plan_id.chars().count() <= 256);
        assert!(plan.rationale.chars().count() <= MAX_RATIONALE_CHARS);
        assert!(record.rationale.chars().count() <= MAX_RATIONALE_CHARS);
        assert!(record.rejected_candidates.len() <= MAX_RECORDED_CANDIDATES);
        assert!(record.rejected_candidates.iter().all(|entry| entry.chars().count() <= MAX_CANDIDATE_CHARS));
    }

    #[tokio::test]
    async fn planner_with_decision_records_inputs_alternatives_rejections_and_validation() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let mut other_gpu = a4000.clone();
        other_gpu.id = "gpu:uuid:other".into();
        let mut intel = gpu("Intel Graphics", Vendor::Intel, 0, 0);
        intel.id = "gpu:uuid:intel".into();
        intel.supported_backends = vec![BackendKind::Vulkan];
        intel.compute.architecture = GpuArchitecture::IntelXe { generation: "Xe".into() };

        let mut tech = descriptor(sm86());
        tech.known_limitations = vec!["sm_86 only".into()];
        tech.validation_evidence.push(evidence(&a4000));
        let mut blocked = descriptor(sm86());
        blocked.id = "blocked-tech".into();
        blocked.blocker = Some(blocker(BlockerKind::Security, "security policy"));

        let req = requirements(Some(8 << 30));
        let candidates = [tech.clone(), blocked];
        let devices = [a4000.clone(), other_gpu, intel];
        let (plan, record) = DefaultExecutionPlanner.plan_with_decision(&req, &candidates, &devices, "decision-1", 1_700_000_000_000).await.unwrap();

        assert_eq!(plan.selected_devices, vec![a4000.id.clone()]);
        assert!(!plan.requires_user_approval);
        assert!(plan.rationale.contains("FunctionValidated at L3Functional"));
        assert!(plan.rationale.contains("sm_86 only"));
        assert!(plan.rationale.contains("alternatives: [amperite 0.1 on gpu:uuid:other: Experimental"));
        assert!(plan.rationale.contains("rejected: ["));
        assert_eq!(record.decision_id, "decision-1");
        assert_eq!(record.plan_id, plan.plan_id);
        assert_eq!(record.chosen_backend, "amperite@0.1");
        assert_eq!(record.rationale, plan.rationale);
        assert_eq!(record.timestamp_ms, 1_700_000_000_000);
        assert_eq!(record.inputs.get("task").map(String::as_str), Some("text_generation"));
        assert_eq!(record.inputs.get("model_id").map(String::as_str), Some("model-a"));
        assert_eq!(record.inputs.get("user_device_selection").map(String::as_str), Some("auto"));
        assert_eq!(record.inputs.get("device_id").map(String::as_str), Some(a4000.id.as_str()));
        assert!(
            record.rejected_candidates.iter().any(|entry| entry.contains("blocked-tech") && entry.contains("BlockedSecurity")),
            "{:?}",
            record.rejected_candidates
        );
        assert!(
            record.rejected_candidates.iter().any(|entry| entry.contains("gpu:uuid:intel") && entry.contains("Unsupported")),
            "{:?}",
            record.rejected_candidates
        );
        assert!(record.rejected_candidates.iter().any(|entry| entry.contains("gpu:uuid:other") && entry.contains("Experimental")));

        let mut other_req = req;
        other_req.model_id = Some("model-b".into());
        let other_plan = DefaultExecutionPlanner.plan(&other_req, std::slice::from_ref(&tech), std::slice::from_ref(&a4000)).await.unwrap();
        assert_ne!(other_plan.plan_id, plan.plan_id, "plan identity includes the task/model context");
    }

    fn validated_tech(id: &str, precisions: &[&str], device: &DeviceProfile) -> TechnologyDescriptor {
        let mut tech = descriptor(sm86());
        tech.id = id.into();
        tech.supported_precisions = precisions.iter().map(|p| p.to_string()).collect();
        let mut proof = evidence(device);
        proof.technology_id = id.into();
        tech.validation_evidence.push(proof);
        tech
    }

    fn benchmark(technology: &str, device: &DeviceProfile, decode: Option<u64>, vram: Option<u64>) -> BenchmarkRecord {
        BenchmarkRecord {
            record_id: format!("b-{technology}"),
            technology_id: technology.into(),
            upstream_commit: None,
            adapter_version: None,
            device_id: device.id.clone(),
            driver_version: None,
            runtime_version: None,
            cpu: None,
            ram_bytes: None,
            numa_node: None,
            storage: None,
            backend_version: "0.1".into(),
            model_id: None,
            model_hash: None,
            quantization: None,
            prompt_tokens: None,
            output_tokens: None,
            context_length: None,
            batch_size: None,
            concurrency: None,
            cache_policy: None,
            multi_gpu_mode: None,
            temperature_celsius: None,
            repeats: 3,
            cold_start_ms: None,
            warm_ttft_ms: None,
            prefill_tokens_per_sec: None,
            decode_tokens_per_sec: decode,
            peak_vram_bytes: vram,
            peak_ram_bytes: None,
        }
    }

    async fn chosen(profile: OptimizationProfile, techs: &[TechnologyDescriptor], device: &DeviceProfile, benchmarks: &[BenchmarkRecord]) -> String {
        let mut req = requirements(Some(8 << 30));
        req.optimization_profile = profile;
        let (plan, _) = DefaultExecutionPlanner.plan_with_decision_measured(&req, techs, std::slice::from_ref(device), benchmarks, "d", 1).await.unwrap();
        plan.backend_id
    }

    #[tokio::test]
    async fn profiles_order_validated_paths_by_measurements_and_precision() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        // "aaa" would win the identity tie-break; the profile must override it.
        let fast = validated_tech("zzz-fast", &["fp16"], &a4000);
        let small = validated_tech("mmm-small", &["fp16"], &a4000);
        let fidelity = validated_tech("aaa-fidelity", &["fp32", "fp16"], &a4000);
        let techs = [fast, small, fidelity];
        let marks = [
            benchmark("zzz-fast", &a4000, Some(120), Some(10 << 30)),
            benchmark("mmm-small", &a4000, Some(60), Some(4 << 30)),
            benchmark("aaa-fidelity", &a4000, Some(30), Some(14 << 30)),
        ];
        assert_eq!(chosen(OptimizationProfile::Performance, &techs, &a4000, &marks).await, "zzz-fast");
        assert_eq!(chosen(OptimizationProfile::Balanced, &techs, &a4000, &marks).await, "zzz-fast");
        assert_eq!(chosen(OptimizationProfile::MemoryEfficient, &techs, &a4000, &marks).await, "mmm-small");
        assert_eq!(chosen(OptimizationProfile::Quality, &techs, &a4000, &marks).await, "aaa-fidelity");
        // Without measurements the profile cannot tell the paths apart: the
        // stable identity tie-break decides, as before.
        assert_eq!(chosen(OptimizationProfile::Performance, &techs, &a4000, &[]).await, "aaa-fidelity");
        // A measured path beats an unmeasured one.
        let only_small = [benchmark("mmm-small", &a4000, Some(60), Some(4 << 30))];
        assert_eq!(chosen(OptimizationProfile::Performance, &techs, &a4000, &only_small).await, "mmm-small");
    }

    #[tokio::test]
    async fn a_profile_never_admits_an_unvalidated_path_even_if_it_is_faster() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let validated = validated_tech("slow-validated", &["fp16"], &a4000);
        let mut unvalidated = descriptor(sm86());
        unvalidated.id = "fast-unvalidated".into();
        let marks = [benchmark("slow-validated", &a4000, Some(10), None), benchmark("fast-unvalidated", &a4000, Some(500), None)];
        for profile in [OptimizationProfile::Performance, OptimizationProfile::Balanced, OptimizationProfile::MemoryEfficient, OptimizationProfile::Quality] {
            assert_eq!(chosen(profile, &[unvalidated.clone(), validated.clone()], &a4000, &marks).await, "slow-validated");
        }
    }

    #[tokio::test]
    async fn there_is_no_silent_cpu_path_for_a_gpu_task() {
        let cpu = DeviceProfile::empty("cpu:0".into(), DeviceKind::Cpu, Vendor::Unknown, "CPU".into());
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let tech = validated_tech("amperite", &["fp16"], &a4000);
        let req = requirements(Some(8 << 30));
        assert!(req.requires_gpu);
        let error = DefaultExecutionPlanner.plan(&req, std::slice::from_ref(&tech), std::slice::from_ref(&cpu)).await.unwrap_err();
        assert!(matches!(error, RuntimeError::ResourceRejected(_)), "{error:?}");
        // With a GPU present the CPU is only an announced fallback, never the choice.
        let plan = DefaultExecutionPlanner.plan(&req, std::slice::from_ref(&tech), &[cpu, a4000.clone()]).await.unwrap();
        assert_eq!(plan.selected_devices, vec![a4000.id.clone()]);
        let fallback = plan.fallback_plan.expect("announced fallback");
        assert!(fallback.requires_user_notice);
    }

    #[tokio::test]
    async fn failure_cases_map_to_the_documented_results() {
        let a4000 = gpu("NVIDIA RTX A4000", Vendor::Nvidia, 8, 6);
        let tech = validated_tech("amperite", &["fp16"], &a4000);
        // Unsupported GPU: another architecture.
        let sm80 = gpu("NVIDIA A100", Vendor::Nvidia, 8, 0);
        assert_eq!(evaluate(&tech, Some(&sm80), &requirements(None)).await.result, CompatibilityResult::Unsupported);
        // Driver too old: a missing dependency, never validated.
        let mut old_driver = a4000.clone();
        old_driver.driver_version = Some("500.1".into());
        let report = evaluate(&tech, Some(&old_driver), &requirements(None)).await;
        assert_eq!(report.result, CompatibilityResult::MissingDependency, "{:?}", report.reasons);
        // Numeric deviation ends validation: evidence for a changed driver does not carry over.
        let mut changed = a4000.clone();
        changed.driver_version = Some("620.80.00".into());
        let report = evaluate(&tech, Some(&changed), &requirements(None)).await;
        assert!(!report.is_auto_selectable());
        // Insufficient VRAM is a rejection, not a quiet downgrade.
        let report = evaluate(&tech, Some(&a4000), &requirements(Some(64 << 30))).await;
        assert!(!report.is_auto_selectable(), "{:?}", report.result);
    }
}

#[cfg(test)]
mod rule_tests {
    use super::tests::{descriptor, evidence, gpu, requirements, sm86};
    use super::*;
    use cfa4_ai_runtime_api::{Vendor, VramBreakdown};

    fn set(version: u64, contents: Vec<GpuRuleContent>) -> GpuRuleSet {
        GpuRuleSet { version, rules: contents.into_iter().enumerate().map(|(i, content)| GpuRule { id: format!("r{i}"), content }).collect() }
    }

    async fn plan(
        need: u64,
        devices: &[DeviceProfile],
        technology: &TechnologyDescriptor,
        rules: &GpuRuleSet,
    ) -> Result<(ExecutionPlan, DecisionRecord), RuntimeError> {
        DefaultExecutionPlanner.plan_with_decision_ruled(&requirements(Some(need)), std::slice::from_ref(technology), devices, &[], rules, "d", 1).await
    }

    fn validated() -> (Vec<DeviceProfile>, TechnologyDescriptor) {
        let first = gpu("card-a", Vendor::Nvidia, 8, 6);
        let second = gpu("card-b", Vendor::Nvidia, 8, 6);
        let mut technology = descriptor(sm86());
        technology.validation_evidence = vec![evidence(&first), evidence(&second)];
        (vec![first, second], technology)
    }

    #[tokio::test]
    async fn approved_rules_exclude_reserve_and_prefer_and_are_part_of_the_record() {
        let (devices, technology) = validated();
        let (free, unruled) = plan(4 << 30, &devices, &technology, &GpuRuleSet::default()).await.expect("plan");
        assert_eq!(free.selected_devices, vec![devices[0].id.clone()]);
        assert_eq!(unruled.inputs.get("gpu_rules_version").map(String::as_str), Some("0"));
        let second = device_fingerprint(&devices[1]);
        let prefer = set(3, vec![GpuRuleContent::Prefer { model_id: "model-a".into(), device_fingerprint: second.clone(), technology: "amperite@0.1".into() }]);
        let (preferred, record) = plan(4 << 30, &devices, &technology, &prefer).await.expect("plan");
        assert_eq!(preferred.selected_devices, vec![devices[1].id.clone()]);
        assert_ne!(preferred.plan_id, free.plan_id);
        assert_eq!((record.inputs["gpu_rules_version"].as_str(), record.inputs["gpu_rules_applied"].as_str()), ("3", "r0"));
        // G-AC-10: the same input and rule version give the same decision
        assert_eq!(plan(4 << 30, &devices, &technology, &prefer).await.expect("again").1, record);

        let first = device_fingerprint(&devices[0]);
        let exclude = set(4, vec![GpuRuleContent::Exclude { technology: "amperite@0.1".into(), device_fingerprint: first.clone(), model_id: None }]);
        assert_eq!(plan(4 << 30, &devices, &technology, &exclude).await.expect("plan").0.selected_devices, vec![devices[1].id.clone()]);
        assert!(plan(4 << 30, &devices[..1], &technology, &exclude).await.is_err());

        // A margin adds to the need; 12 GiB are free, so 11 + 2 no longer fit.
        let margin = set(5, vec![GpuRuleContent::VramMargin { device_fingerprint: first, margin_bytes: 2 << 30 }]);
        assert_eq!(plan(4 << 30, &devices[..1], &technology, &margin).await.expect("fits").0.vram_budget_bytes, Some(6 << 30));
        assert!(plan(11 << 30, &devices[..1], &technology, &margin).await.is_err());
        assert!(plan(11 << 30, &devices[..1], &technology, &GpuRuleSet::default()).await.is_ok());
    }

    #[tokio::test]
    async fn the_vram_breakdown_only_raises_the_budget_and_unknown_is_not_zero() {
        let (devices, technology) = validated();
        let one = &devices[..1];
        let planned = async |min: Option<u64>, items: Option<VramBreakdown>| {
            let mut req = requirements(min);
            req.vram_breakdown = items;
            DefaultExecutionPlanner.plan_with_decision(&req, std::slice::from_ref(&technology), one, "d", 1).await
        };
        let budget = |result: Result<(ExecutionPlan, DecisionRecord), RuntimeError>| result.expect("plan").0.vram_budget_bytes;
        let items = |weights, scratch| Some(VramBreakdown { weights_bytes: weights, scratch_bytes: scratch, ..VramBreakdown::default() });

        assert_eq!(budget(planned(Some(4 << 30), items(Some(1 << 30), None)).await), Some(4 << 30));
        assert_eq!(budget(planned(Some(4 << 30), items(Some(5 << 30), Some(1 << 30))).await), Some(6 << 30));
        assert_eq!(budget(planned(None, items(None, None)).await), None, "unknown stays unknown");
        assert!(planned(Some(1 << 30), items(Some(u64::MAX), Some(u64::MAX))).await.is_err(), "no wrap around");
    }

    #[tokio::test]
    async fn a_rule_never_admits_an_unvalidated_path() {
        let (devices, technology) = validated();
        let other = gpu("card-x", Vendor::Amd, 8, 6);
        let prefer = set(
            1,
            vec![GpuRuleContent::Prefer { model_id: "model-a".into(), device_fingerprint: device_fingerprint(&other), technology: "amperite@0.1".into() }],
        );
        // G-AC-12: a simulated AMD card beside the NVIDIA one; it has no evidence, so no rule selects it
        let both = [other, devices[0].clone()];
        assert_eq!(plan(4 << 30, &both, &technology, &prefer).await.expect("plan").0.selected_devices, vec![devices[0].id.clone()]);
    }
}
