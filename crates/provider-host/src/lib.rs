//! The provider host (CFA4-AG-UI-INTEGRATION-001 §6.2, phase F5).
//!
//! The engine does not open connections for AI providers: it starts `cfa4-provider-host`, a
//! confined process (`ProcessKind::ProviderHost`: no project files, no program start, TCP to the
//! configured ports only), and talks to it over a Unix socket in a private 0700 directory.
//! [`ProviderRuntime`] puts one endpoint behind the `InferenceRuntime` contract.
//!
//! * One request per connection: a JSON line in, JSON event lines out. Closing the connection
//!   cancels the request, and the host then closes its connection to the server.
//! * A destination on this computer is plain HTTP; anything else is HTTPS with certificate and
//!   name verification, and only when the host was started `external`. A gateway or a provider
//!   gets a request only with the user's consent (`cfa4-provider`). No redirect is followed and
//!   nothing is retried; fallback is [`ProviderHost::chat_with_fallback`], in the user's order.
//! * Landlock limits ports, not addresses: which host is reached is decided here.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod client;
mod http;
mod keys;
mod server;
mod tls;
mod upstream;
mod wire;

pub use client::{FallbackPolicy, HostProcess, ProviderHost, ProviderRuntime, Switch};
pub use keys::{KeyError, KeySource, MAX_KEY, NoKeys};
pub use server::{HostConfig, HostOptions, host_profile, serve, serve_with};
pub use tls::{Resolver, Roots};
pub use wire::{ChatRequest, DiscoveredServer, EndpointInfo, Event, Health, ModelInfo, Request, SOCKET_NAME};
