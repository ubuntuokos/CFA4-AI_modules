//! Agent skills for the engine (SKILLEVALUATOR P1; plan `https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-DEV-NVIDIA-SKILLEVALUATOR-001-`).
//!
//! A thin Rust façade over the Python entry point `python -m cfa4_devtools.skillqa` (P-Q1): the
//! policy and the gate logic live in one place, the Python side. This crate has five parts:
//!
//! - [`runner`]: starts the entry point in its own process group with a cleared environment, a
//!   time limit and an output limit; a hang, a crash, garbage or an oversized answer is a
//!   [`SkillsError`], never a crash of CFA4;
//! - [`envelope`]: parses and checks the `cfa4.skillqa.result/1` envelope (skill content is
//!   hostile data: every incoming JSON is checked, text is stripped of control characters);
//! - [`registry`]: a read-only view of the file registry (`list`, latest `report`), so the
//!   list works without Python;
//! - [`state`]: the read-only `skill.state` projection for the router (P-O1), failing closed;
//! - [`load`](mod@load): the `SKILL.md` text of an approved skill, for CFA4's own agents (SM-D).
//!
//! No `unsafe`, no `unwrap`, no network, no skill execution.

pub mod envelope;
pub mod load;
pub mod registry;
pub mod runner;
pub mod state;

pub use envelope::{Envelope, SkillsError};
