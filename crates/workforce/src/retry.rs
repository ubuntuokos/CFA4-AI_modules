//! Operation-type retry matrix (plan §6.2.1) and timeout reconciliation.

use serde::{Deserialize, Serialize};

use crate::error::WorkforceError;

/// The operation types of the retry matrix, including the AI-job row (FINAL 1.3 §6.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationType {
    ReadOnly,
    Deterministic,
    ModelCall,
    /// An AI job is retried only by the `ai-runner` (`MAX_ATTEMPTS = 3`). The outer
    /// layer, including the Director and the WorkPlan, must not retry it.
    AiJob,
    ProjectMutation,
    ExternalWrite,
    Irreversible,
}

/// What the matrix allows for one operation type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryRule {
    pub automatic_retry: bool,
    pub requires_idempotency: bool,
    pub requires_resource_check: bool,
    pub preview_then_apply: bool,
    pub reconcile_on_timeout: bool,
    pub max_attempts: u32,
}

/// Looks up the retry rule for `op`.
pub fn retry_rule(op: OperationType) -> RetryRule {
    match op {
        OperationType::ReadOnly => RetryRule {
            automatic_retry: true,
            requires_idempotency: false,
            requires_resource_check: false,
            preview_then_apply: false,
            reconcile_on_timeout: false,
            max_attempts: 3,
        },
        OperationType::Deterministic => RetryRule {
            automatic_retry: true,
            requires_idempotency: true,
            requires_resource_check: false,
            preview_then_apply: false,
            reconcile_on_timeout: false,
            max_attempts: 3,
        },
        OperationType::ModelCall => RetryRule {
            automatic_retry: true,
            requires_idempotency: true,
            requires_resource_check: true,
            preview_then_apply: false,
            reconcile_on_timeout: true,
            max_attempts: 2,
        },
        OperationType::AiJob => RetryRule {
            automatic_retry: false,
            requires_idempotency: true,
            requires_resource_check: true,
            preview_then_apply: false,
            reconcile_on_timeout: true,
            max_attempts: 1,
        },
        OperationType::ProjectMutation => RetryRule {
            automatic_retry: false,
            requires_idempotency: true,
            requires_resource_check: false,
            preview_then_apply: true,
            reconcile_on_timeout: true,
            max_attempts: 1,
        },
        OperationType::ExternalWrite => RetryRule {
            automatic_retry: false,
            requires_idempotency: true,
            requires_resource_check: false,
            preview_then_apply: false,
            reconcile_on_timeout: true,
            max_attempts: 1,
        },
        OperationType::Irreversible => RetryRule {
            automatic_retry: false,
            requires_idempotency: true,
            requires_resource_check: false,
            preview_then_apply: false,
            reconcile_on_timeout: true,
            max_attempts: 1,
        },
    }
}

/// Inputs that a retry decision needs besides the operation type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryRequest {
    pub operation: OperationType,
    pub attempt: u32,
    pub has_idempotency_key: bool,
    pub resource_ok: bool,
    pub timed_out: bool,
}

/// Decides whether another attempt is allowed. Timeout of an external or
/// irreversible operation yields [`WorkforceError::ReconciliationRequired`].
pub fn admit_retry(request: RetryRequest) -> Result<(), WorkforceError> {
    let rule = retry_rule(request.operation);
    if request.timed_out && rule.reconcile_on_timeout {
        return Err(WorkforceError::ReconciliationRequired);
    }
    if !rule.automatic_retry {
        return Err(WorkforceError::RetryForbidden);
    }
    if rule.requires_idempotency && !request.has_idempotency_key {
        return Err(WorkforceError::Idempotency);
    }
    if rule.requires_resource_check && !request.resource_ok {
        return Err(WorkforceError::RetryForbidden);
    }
    if request.attempt >= rule.max_attempts {
        return Err(WorkforceError::RetryForbidden);
    }
    Ok(())
}
