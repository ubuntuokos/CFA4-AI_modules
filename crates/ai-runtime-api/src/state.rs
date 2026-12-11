//! Runtime, model and job state machines (plan §5, §6, §7).
//!
//! A transition not listed here is refused; callers must never write a state
//! directly. Terms follow the plan; where the plan's diagram is silent the
//! narrowest reading is used (AGENTS.md R0.1) and listed in the README.

use serde::{Deserialize, Serialize};

use crate::{ModelState, RuntimeError, RuntimeState};

/// The data-free kind of a [`RuntimeState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeStateKind {
    NotInstalled,
    Disabled,
    Starting,
    Ready,
    Degraded,
    Stopping,
    Stopped,
    Failed,
}

impl RuntimeState {
    pub fn kind(&self) -> RuntimeStateKind {
        match self {
            Self::NotInstalled => RuntimeStateKind::NotInstalled,
            Self::Disabled => RuntimeStateKind::Disabled,
            Self::Starting => RuntimeStateKind::Starting,
            Self::Ready => RuntimeStateKind::Ready,
            Self::Degraded { .. } => RuntimeStateKind::Degraded,
            Self::Stopping => RuntimeStateKind::Stopping,
            Self::Stopped => RuntimeStateKind::Stopped,
            Self::Failed { .. } => RuntimeStateKind::Failed,
        }
    }

    /// Returns `next` if the move is allowed, otherwise an `Internal` error.
    pub fn transition(&self, next: RuntimeState) -> Result<RuntimeState, RuntimeError> {
        use RuntimeStateKind as K;
        let allowed = matches!(
            (self.kind(), next.kind()),
            (K::NotInstalled, K::Disabled)
                | (K::Disabled, K::Starting)
                | (K::Starting, K::Ready | K::Failed)
                | (K::Ready, K::Degraded | K::Stopping)
                | (K::Degraded, K::Ready | K::Starting | K::Stopping)
                | (K::Stopping, K::Stopped)
                // The plan leaves "after Stopped" open: only an explicit user
                // enable (Starting) or disable (Disabled) may follow.
                | (K::Stopped, K::Starting | K::Disabled)
                // User repair or retry after diagnosis; never an automatic loop.
                | (K::Failed, K::Starting)
        );
        if allowed { Ok(next) } else { Err(RuntimeError::Internal(format!("illegal runtime transition {:?} -> {:?}", self.kind(), next.kind()))) }
    }
}

/// The data-free kind of a [`ModelState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelStateKind {
    Unknown,
    Registered,
    MissingFiles,
    HashMismatch,
    LicensePending,
    Assessing,
    Incompatible,
    ResourceInsufficient,
    Ready,
    Loading,
    Resident,
    Evicting,
    Failed,
}

impl ModelState {
    pub fn kind(&self) -> ModelStateKind {
        match self {
            Self::Unknown => ModelStateKind::Unknown,
            Self::Registered => ModelStateKind::Registered,
            Self::MissingFiles => ModelStateKind::MissingFiles,
            Self::HashMismatch => ModelStateKind::HashMismatch,
            Self::LicensePending => ModelStateKind::LicensePending,
            Self::Assessing => ModelStateKind::Assessing,
            Self::Incompatible { .. } => ModelStateKind::Incompatible,
            Self::ResourceInsufficient { .. } => ModelStateKind::ResourceInsufficient,
            Self::Ready => ModelStateKind::Ready,
            Self::Loading => ModelStateKind::Loading,
            Self::Resident => ModelStateKind::Resident,
            Self::Evicting => ModelStateKind::Evicting,
            Self::Failed { .. } => ModelStateKind::Failed,
        }
    }

    /// Inference is allowed only on a resident model.
    pub fn inference_allowed(&self) -> bool {
        matches!(self, Self::Resident)
    }

    /// Returns `next` if the move is allowed, otherwise an `Internal` error.
    pub fn transition(&self, next: ModelState) -> Result<ModelState, RuntimeError> {
        use ModelStateKind as K;
        let from = self.kind();
        let to = next.kind();
        let integrity_loss = matches!(to, K::MissingFiles | K::HashMismatch | K::Failed) && matches!(from, K::Registered | K::Ready | K::Loading | K::Resident);
        let allowed = integrity_loss
            || matches!(
                (from, to),
                (K::Unknown, K::Registered)
                    | (K::Registered, K::Assessing)
                    | (
                        K::Assessing,
                        K::Incompatible | K::ResourceInsufficient | K::LicensePending | K::Ready
                    )
                    // Re-assessment after licence acceptance, a hardware change or a repair.
                    | (
                        K::LicensePending
                            | K::ResourceInsufficient
                            | K::Incompatible
                            | K::MissingFiles
                            | K::HashMismatch
                            | K::Failed,
                        K::Assessing
                    )
                    | (K::Ready, K::Loading)
                    | (K::Loading, K::Resident)
                    | (K::Resident, K::Evicting)
                    | (K::Evicting, K::Ready)
            );
        if allowed { Ok(next) } else { Err(RuntimeError::Internal(format!("illegal model transition {from:?} -> {to:?}"))) }
    }
}

/// Inference job states (plan §7). The Job Manager owns the instances; the
/// vocabulary is shared so the runtime and the UI agree on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum JobState {
    Created,
    Validating,
    Queued,
    ResourceAdmission,
    WaitingForResources,
    BlockedByPolicy,
    LoadingModel,
    Running,
    Streaming,
    Cancelling,
    RuntimeFault,
    Recovering,
    Finalizing,
    Completed,
    Cancelled,
    Failed,
}

impl JobState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Failed)
    }

    /// True while the engine may hold resources for the job.
    pub fn is_in_flight(self) -> bool {
        matches!(self, Self::LoadingModel | Self::Running | Self::Streaming | Self::Cancelling | Self::Finalizing)
    }

    pub fn transition(self, next: JobState) -> Result<JobState, RuntimeError> {
        use JobState as J;
        let allowed = matches!(
            (self, next),
            (J::Created, J::Validating)
                | (J::Validating, J::Queued | J::Failed)
                | (J::Queued, J::ResourceAdmission | J::Cancelled)
                | (J::ResourceAdmission, J::WaitingForResources | J::BlockedByPolicy | J::LoadingModel)
                | (J::WaitingForResources, J::ResourceAdmission | J::Cancelled)
                | (J::BlockedByPolicy, J::Cancelled | J::Failed)
                | (J::LoadingModel, J::Running | J::Cancelling | J::RuntimeFault)
                | (J::Running, J::Streaming | J::Finalizing | J::Cancelling | J::RuntimeFault)
                | (J::Streaming, J::Finalizing | J::Cancelling | J::RuntimeFault)
                | (J::Cancelling, J::Cancelled)
                | (J::RuntimeFault, J::Recovering)
                | (J::Recovering, J::Queued | J::Failed)
                | (J::Finalizing, J::Completed | J::Failed)
        );
        if allowed { Ok(next) } else { Err(RuntimeError::Internal(format!("illegal job transition {self:?} -> {next:?}"))) }
    }
}
