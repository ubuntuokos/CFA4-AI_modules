//! The camera RAW adapter protocol (CFA4-PROCODEC-002 11.1).
//!
//! A vendor SDK (Blackmagic RAW, later others) never loads into the CFA4 process: an *adapter*
//! program links the SDK and talks to CFA4 over its standard input and output with the
//! versioned messages of [`protocol`]. This crate has the three parts both sides need:
//!
//! - [`protocol`]: the messages and their framing, bounded and checked on every read;
//! - [`adapter`]: [`adapter::serve`], the adapter side's loop (an adapter implements
//!   [`adapter::Adapter`] and calls `serve` from `main`);
//! - [`host`]: [`host::RawClip`], CFA4's side: it starts the adapter in its own process group
//!   with a cleared environment, checks the version, and turns every crash, hang, malformed
//!   message and oversized frame into an [`host::AdapterError`], never into a crash of CFA4.
//!
//! No `unsafe`, no vendor code and no media in this crate. See the README for the wire format.

pub mod adapter;
pub mod host;
pub mod protocol;
