//! CFA4 AI inference runtime contract (CFA4-MAGNITUDE-RUNTIME-ADOPTION-001, F1).
//!
//! Engine-agnostic: no upstream engine type, no network, no download. The
//! Magnitude adapter (a later crate) implements the traits; applications and the
//! Job Manager see only these types.

mod ahto;
mod discovered;
mod error;
mod gpu_rules;
mod providers;
mod report;
mod state;
mod stream;
mod technology;
mod traits;
mod types;
mod validate;

#[cfg(any(test, feature = "mock"))]
pub mod mock;

pub use ahto::*;
pub use discovered::{DiscoveredRuntime, discovered_runtimes};
pub use error::{RetryClass, RuntimeError};
pub use gpu_rules::{GpuRule, GpuRuleContent, GpuRuleSet, device_fingerprint};
pub use providers::{ProviderListing, ProviderRecord, ProviderRegistry, ProviderStatus};
pub use report::{CompileOutcome, ExecutionReport, Fallback};
pub use state::{JobState, ModelStateKind, RuntimeStateKind};
pub use stream::collect_stream;
pub use technology::*;
pub use traits::{InferenceRuntime, ModelRegistry, RuntimeProviderFactory};
pub use types::*;
pub use validate::{PathAllowlist, RequestLimits, check_ready_preconditions, sha256_file, validate_registration};

#[cfg(test)]
mod tests;
