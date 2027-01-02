//! The engine side of the AI job tool calls (CFA4-AI-JOBS-001 WP4, D-B, D5; WP5 approval): one
//! engine command per tool call, refused for `human_only` commands and for writing commands
//! without the person's approval, and the `AgentHost` sandbox profile the call runs in.
//!
//! `cfa4-ai-jobs` defines the [`ToolHost`] port and never links the engine (D-I); this module is
//! the real binding, in the AI repository's engine. The loop gets the approval per call from the
//! approval port (WP5): `needs_approval` says which commands are writing commands (`journal`),
//! and only an `APPROVED` decision passes `approved = true` to [`run`].
//!
//! **The profile is not applied yet (WP8).** [`EngineToolHost::call`] runs `Session::execute` in
//! the engine's own process, so the `AgentHost` profile is data only ([`profile`],
//! [`EngineToolHost::profile`]). `cfa4_sandbox::apply` confines a whole process once and
//! irreversibly, so real confinement needs a separate `AgentHost` process that applies the
//! profile at start-up and takes the calls over IPC. That process and its binding are part of
//! WP8 (plan CFA4-AI-JOBS-001 §6).

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use cfa4_ai_jobs::step::MAX_ERROR_CHARS;
use cfa4_ai_jobs::{ToolHost, ToolResult};
use serde_json::Value;

use crate::Session;
use crate::security;

/// The stable code of a refused tool call (`AiJobsError::ToolDenied`).
pub const TOOL_DENIED: &str = "AIJOB_TOOL_DENIED";

/// Commands only a person may call (ADR-0026, R5.12): an agent never calls them.
pub const HUMAN_ONLY: &[&str] = &[
    "expr.approve",
    "expr.revoke",
    "cameraAi.approve",
    "cameraAi.reject",
    "cameraAi.acceptLicense",
    "models.license.accept",
    "models.license.revoke",
    "models.run.approve",
    "models.run.revoke",
    "models.behaviour.set",
    "models.remove",
    "models.convert.approve",
    "models.stems.install",
    "models.adapter.attach",
    // editor ADR 0026, amendment 1: what widens, or erases the record of, the skills an agent may load
    "skill.activate",
    "skill.review",
    "skill.release",
    "skill.delete",
    "skill.harness.install",
    // CFA4-AGENTIC-INTELLIGENCE-001 6.8: what confirms, rewinds or moves project memory
    "memory.confirm",
    "memory.restore",
    "memory.space.resolve",
    "memory.transfer.apply",
    "memory.export",
    "memory.import",
];

/// Whether `tool` is a `human_only` command.
pub fn is_human_only(tool: &str) -> bool {
    HUMAN_ONLY.contains(&tool)
}

/// The sandbox profile an AI job's tool calls run in (D5): the `AgentHost` kind.
pub fn profile(s: &Session) -> cfa4_sandbox::Profile {
    cfa4_sandbox::Profile::for_process(cfa4_sandbox::ProcessKind::AgentHost, &security::context(s))
}

fn denied(reason: impl std::fmt::Display) -> ToolResult {
    ToolResult { ok: false, output: Value::Null, error: Some(format!("{TOOL_DENIED}: {reason}")) }
}

fn truncated(text: String) -> String {
    if text.chars().count() <= MAX_ERROR_CHARS {
        return text;
    }
    text.chars().take(MAX_ERROR_CHARS).collect()
}

/// Runs one engine command for an AI job and returns its result as a [`ToolResult`].
///
/// A `human_only` command is refused, and so is an unknown tool. A writing command (`journal`)
/// is refused unless `approved` is true: the loop sets it only after a person approved the call
/// on the approval ledger (WP5). A failed command is `ok: false` with its error text, cut to
/// `MAX_ERROR_CHARS`; it is not an error of the run.
pub fn run(s: &mut Session, tool: &str, input: &Value, approved: bool) -> ToolResult {
    if is_human_only(tool) {
        return denied(format_args!("`{tool}` is a human_only command; an agent cannot call it"));
    }
    let Some(spec) = crate::commands::find(tool) else {
        return denied(format_args!("unknown tool `{tool}`"));
    };
    if spec.journal && !approved {
        return denied(format_args!("`{tool}` is a writing command and needs approval"));
    }
    match s.execute(tool, input.clone()) {
        Ok(output) => ToolResult { ok: true, output, error: None },
        Err(e) => ToolResult { ok: false, output: Value::Null, error: Some(truncated(e.to_string())) },
    }
}

/// The engine-side [`ToolHost`]: one engine session behind a mutex. Writing commands need the
/// person's approval per call; the loop supplies it (`approved`).
pub struct EngineToolHost {
    session: Arc<Mutex<Session>>,
}

impl EngineToolHost {
    /// A host over `session`: queries run, writing commands wait for the loop's approval.
    pub fn new(session: Arc<Mutex<Session>>) -> Self {
        Self { session }
    }

    /// The sandbox profile of the session's tool calls (D5).
    pub fn profile(&self) -> cfa4_sandbox::Profile {
        let session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        profile(&session)
    }
}

#[async_trait]
impl ToolHost for EngineToolHost {
    /// A command is a writing command when its spec records it in the journal (`spec.journal`).
    fn needs_approval(&self, tool: &str) -> bool {
        crate::commands::find(tool).is_some_and(|spec| spec.journal)
    }

    async fn call(&self, tool: &str, input: &Value, approved: bool) -> ToolResult {
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let result = run(&mut session, tool, input, approved);
        drop(session);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_query_runs_without_approval() {
        let mut s = Session::default();
        let r = run(&mut s, "security.status", &json!({}), false);
        assert!(r.ok, "{r:?}");
        assert!(r.output["support"]["seccomp"].is_boolean(), "{r:?}");
        assert!(r.error.is_none());
    }

    #[test]
    fn a_writing_command_needs_approval() {
        let mut s = Session::default();
        let r = run(&mut s, "file.openDemoProject", &json!({}), false);
        assert!(!r.ok, "{r:?}");
        assert!(r.error.as_deref().is_some_and(|e| e.starts_with(TOOL_DENIED)), "{r:?}");
        assert!(s.history.undo.is_empty() && s.journal.is_empty(), "nothing ran");
        let r = run(&mut s, "file.openDemoProject", &json!({}), true);
        assert!(r.ok, "{r:?}");
        assert!(!s.journal.is_empty(), "the writing command ran");
    }

    /// A command that writes a file is a writing command, even if it leaves the project alone.
    #[test]
    fn a_file_export_needs_approval() {
        let path = std::env::temp_dir().join(format!("cfa4-ai-tools-{}.cube", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let input = json!({"lut": "builtin:slog3-sgamut3cine-to-rec709", "path": path.to_string_lossy()});
        let mut s = Session::default();
        let r = run(&mut s, "lut.export", &input, false);
        assert!(!r.ok && r.error.as_deref().is_some_and(|e| e.starts_with(TOOL_DENIED)), "{r:?}");
        assert!(!path.exists(), "nothing was written");
        let r = run(&mut s, "lut.export", &input, true);
        assert!(r.ok, "{r:?}");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn unknown_and_human_only_tools_are_refused() {
        let mut s = Session::default();
        for tool in [
            "no.such.command",
            "expr.approve",
            "expr.revoke",
            "cameraAi.approve",
            "cameraAi.reject",
            "cameraAi.acceptLicense",
            "models.license.accept",
            "models.license.revoke",
            "models.run.approve",
            "models.run.revoke",
        ] {
            let r = run(&mut s, tool, &json!({}), true);
            assert!(!r.ok, "{tool}");
            assert!(r.error.as_deref().is_some_and(|e| e.starts_with(TOOL_DENIED)), "{tool}: {r:?}");
        }
        assert!(s.journal.is_empty());
        assert!(
            is_human_only("expr.approve")
                && is_human_only("expr.revoke")
                && is_human_only("cameraAi.approve")
                && is_human_only("cameraAi.acceptLicense")
                && is_human_only("models.license.accept")
                && is_human_only("models.license.revoke")
                && !is_human_only("models.license.status")
                && is_human_only("models.run.approve")
                && is_human_only("models.run.revoke")
                && !is_human_only("models.run.status")
        );
    }

    #[test]
    fn the_agent_host_profile_has_no_network_and_a_read_only_project() {
        let s = Session { path: Some("/work/film/film.fcproj".into()), ..Session::default() };
        let p = profile(&s);
        assert_eq!(p.kind, cfa4_sandbox::ProcessKind::AgentHost);
        assert_eq!(p.network, cfa4_sandbox::Network::None);
        assert!(p.exec.is_empty());
        assert!(p.read.contains(&std::path::PathBuf::from("/work/film")));
        assert!(!p.write.contains(&std::path::PathBuf::from("/work/film")), "the project is read-only");
    }

    #[tokio::test]
    async fn the_tool_host_runs_queries_and_refuses_writes_without_approval() {
        let session = Arc::new(Mutex::new(Session::default()));
        let host = EngineToolHost::new(session);
        let r = host.call("security.status", &json!({}), false).await;
        assert!(r.ok, "{r:?}");
        assert!(!host.needs_approval("security.status"), "a query needs no approval");
        assert!(host.needs_approval("file.openDemoProject"), "a writing command needs approval");
        let r = host.call("file.openDemoProject", &json!({}), false).await;
        assert!(!r.ok, "{r:?}");
        assert_eq!(host.profile().kind, cfa4_sandbox::ProcessKind::AgentHost);
        // the loop passes `approved = true` only after the person's decision (WP5)
        let r = host.call("file.openDemoProject", &json!({}), true).await;
        assert!(r.ok, "{r:?}");
    }
}
