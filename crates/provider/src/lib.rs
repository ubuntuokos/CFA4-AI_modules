//! Provider policy (CFA4-AG-UI-INTEGRATION-001 §6, phase F5): which OpenAI-compatible endpoint
//! may receive data, what is known about its models, and where local servers usually listen.
//!
//! Data only: no network and no file access. `cfa4-provider-host` does the talking.
//!
//! F6 adds the rules for data that leaves the machine ([`ConsentSet`], [`FallbackChain`],
//! [`Price`]). Nothing here is used by the host yet: it still sends to declared local servers only.
//!
//! **F5 sends to declared local servers only.** An endpoint is addressed by loopback address and
//! port, but the address does not show that the data stays on the machine: a proxy on
//! `127.0.0.1` can forward to a cloud. So the class of an endpoint follows the destination (§6.1):
//! without the user's declaration it is a gateway, and a cloud model makes it external. Both need
//! consent, which is phase F6; until then they are refused.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod capability;
mod consent;
mod cost;
mod discovery;
mod endpoint;
mod fallback;

pub use capability::{Capabilities, Source, Sourced};
pub use consent::{Consent, ConsentSet, DataClass, DataOrigin, MAX_CONSENTS, Outgoing, ProjectId, SendRefusal};
pub use cost::Price;
pub use discovery::{KNOWN_SERVERS, KnownServer, known_name};
pub use endpoint::{
    Address, Declaration, Endpoint, EndpointClass, EndpointSet, HttpsAddress, LocalAddress, Loopback, MAX_ENDPOINTS, MAX_MODEL_NAME, PolicyError,
    is_cloud_model_name,
};
pub use fallback::{Candidate, Delivery, FallbackChain, Retry};

#[cfg(test)]
mod consent_tests;
#[cfg(test)]
mod tests;
