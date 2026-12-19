//! CFA4 NVIDIA Build catalogue adapter, phase F1 of `CFA4-NVIDIA-BUILD-MODEL-MANAGER-001`
//! (layer L2: no UI, no FFI, no network, no `unsafe`).
//!
//! What it does: reads a catalogue snapshot the user imported (a CFA4-internal, versioned JSON
//! file, see [`snapshot`]) and turns it into validated, provenance-carrying metadata entries
//! ([`CatalogEntry`]). What it never does: open a connection, scrape a web page, download or install a
//! model, start anything, or carry a download URL, a file hash or an endpoint. A catalogue entry is a
//! `discovered` model at most (plan §6c.3); getting the files stays the model manager's explicit,
//! user-commanded import path (`cfa4-ai-models`).
//!
//! Rules kept here:
//! - hostile input is an error value (bounded size and counts, unknown fields refused, no `unwrap`);
//! - a value the source does not give is `None` ("unknown"), never guessed; what the source claims is
//!   kept apart from anything CFA4 measures;
//! - the snapshot's SHA-256 and the check time travel with every entry; a stale entry is marked, not dropped;
//! - the licence the source states is data for the user's one-time acceptance, never a block here (D2).

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod entry;
pub mod error;
pub mod snapshot;

pub use entry::{CatalogEntry, EntryLicense, KEY_PREFIX};
pub use error::CatalogError;
pub use snapshot::{FORMAT, MAX_ENTRIES, MAX_SNAPSHOT_BYTES, PROVIDER_ID, Provenance, Snapshot, SnapshotOrigin, VERSION};
