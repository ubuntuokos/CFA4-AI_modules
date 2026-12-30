//! The provider host (CFA4-AG-UI-INTEGRATION-001 §6.2, phase F5).
//!
//! The engine does not open connections for AI providers: it starts `cfa4-provider-host`, a
//! confined process (`ProcessKind::ProviderHost`: no project files, no program start, TCP to the
//! configured ports only), and talks to it over a Unix socket in a private 0700 directory.
//! [`ProviderRuntime`] puts one endpoint behind the `InferenceRuntime` contract.
//!
//! * One request per connection: a JSON line in, JSON event lines out. Closing the connection
//!   cancels the request, and the host then closes its connection to the server.
//! * Only loopback addresses, only endpoints the user declared as local servers, no cloud
//!   models (`cfa4-provider`). No redirect is followed and nothing is retried: retry and fallback
//!   belong to the `ai-runner`.
//! * Landlock limits ports, not addresses: that the host connects to loopback only is enforced
//!   by the address type.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod client;
mod http;
mod server;
mod upstream;
mod wire;

pub use client::{HostProcess, ProviderHost, ProviderRuntime};
pub use server::{HostConfig, host_profile, serve};
pub use wire::{ChatRequest, DiscoveredServer, EndpointInfo, Event, Health, ModelInfo, Request, SOCKET_NAME};
