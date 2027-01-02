//! CFA4 AI service: the editor reaches the inference runtime only through this separate process
//! (owner decision 2026-12-12). It listens on loopback only, requires a bearer token on every
//! route except `/health`, never downloads anything, and exposes no human-only action: the
//! licence acceptance is deliberately absent from this API (R5.12).

pub mod admission;
pub mod api;
pub mod database;
pub mod engine_files;
mod gpu;
pub mod gpus;
pub mod hardware;
pub mod jobs;
pub mod local;
pub mod onnx_jobs;
pub mod recon_jobs;
pub mod server;
pub mod views;
