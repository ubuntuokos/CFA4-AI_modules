//! The tool host port (D-A, D-B): the loop asks for one engine command by its id and gets the
//! command's result. The engine binds the real command registry (`crates/engine/src/ai_tools.rs`
//! in the AI repository, WP4); this crate never links the engine (D-I).
//!
//! A writing command (D4) needs a person's approval: the host says which tools are writing
//! commands ([`ToolHost::needs_approval`]), the loop asks the approval port, and only an
//! `APPROVED` decision passes `approved = true` to [`ToolHost::call`] (WP5).

use async_trait::async_trait;
use serde_json::Value;

use crate::step::ToolResult;

/// The engine side of a tool call: one command id and its JSON input in, one [`ToolResult`] out.
#[async_trait]
pub trait ToolHost: Send + Sync {
    /// Whether `tool` is a writing command that needs a person's approval (D4, D-G). The host
    /// decides from the engine's command specs; a query is `false`.
    fn needs_approval(&self, tool: &str) -> bool;

    /// Runs the command `tool` with the model's `input`. `approved` is true only when a person
    /// approved this writing call through the approval port; the engine refuses a writing command
    /// without it (`AIJOB_TOOL_DENIED`). A refused or failed command is a [`ToolResult`] with
    /// `ok: false` and its error text; it is not an error of the run.
    async fn call(&self, tool: &str, input: &Value, approved: bool) -> ToolResult;
}
