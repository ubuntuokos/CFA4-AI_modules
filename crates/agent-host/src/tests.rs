use super::*;
use serde_json::json;

fn request(id: u64, tool: &str) -> Request {
    Request { id, tool: tool.into(), input: json!({}) }
}

#[test]
fn a_query_runs_and_a_write_becomes_a_proposal_that_does_not_run() {
    let mut s = Session::default();
    match handle(&mut s, &request(1, "security.status")) {
        Reply::Result { id, result } => assert!(id == 1 && result.ok, "{result:?}"),
        other => panic!("{other:?}"),
    }
    match handle(&mut s, &request(2, "file.openDemoProject")) {
        Reply::Proposal { id, tool, .. } => assert!(id == 2 && tool == "file.openDemoProject"),
        other => panic!("{other:?}"),
    }
    assert!(s.journal.is_empty() && s.history.undo.is_empty(), "the host ran nothing that writes");
}

#[test]
fn human_only_and_unknown_tools_are_refused() {
    let mut s = Session::default();
    for tool in ["expr.approve", "cameraAi.reject", "no.such.command"] {
        match handle(&mut s, &request(1, tool)) {
            Reply::Result { result, .. } => assert!(!result.ok && result.error.as_deref().is_some_and(|e| e.starts_with(TOOL_DENIED)), "{tool}: {result:?}"),
            other => panic!("{tool}: {other:?}"),
        }
    }
}

#[test]
fn serve_answers_a_line_per_request_and_survives_bad_lines() {
    let mut s = Session::default();
    let input = b"{\"id\":1,\"tool\":\"security.status\",\"input\":{}}\nnot json\n\n{\"id\":2,\"tool\":\"x\",\"input\":{},\"extra\":1}\n{\"id\":3,\"tool\":\"file.openDemoProject\",\"input\":{}}\n";
    let mut out = Vec::new();
    serve(&mut s, &input[..], &mut out).expect("serve");
    let replies: Vec<Reply> = out.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| serde_json::from_slice(l).expect("reply")).collect();
    assert_eq!(replies.len(), 4);
    assert!(matches!(&replies[0], Reply::Result { id: 1, result } if result.ok));
    assert!(matches!(&replies[1], Reply::Result { id: 0, result } if !result.ok), "a bad line is refused");
    assert!(matches!(&replies[2], Reply::Result { id: 0, result } if !result.ok), "unknown fields are refused");
    assert!(matches!(&replies[3], Reply::Proposal { id: 3, .. }));
    assert!(s.journal.is_empty());
}

#[test]
fn a_line_that_is_too_long_ends_the_host() {
    let mut s = Session::default();
    let long = vec![b'a'; MAX_LINE_BYTES + 10];
    let err = serve(&mut s, &long[..], Vec::new()).expect_err("too long");
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
}

/// A link that runs the host in-process on its own session, the way a child process would.
struct Loop(Session);

impl HostLink for Loop {
    fn exchange(&mut self, request: &Request) -> io::Result<Reply> {
        Ok(handle(&mut self.0, request))
    }
}

struct Writes(Arc<Mutex<Vec<String>>>);

impl Apply for Writes {
    fn apply(&self, tool: &str, _input: &Value) -> ToolResult {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(tool.to_owned());
        ToolResult { ok: true, output: json!({}), error: None }
    }
}

#[tokio::test]
async fn the_client_runs_queries_in_the_host_and_applies_a_write_only_with_the_approval() {
    let applied = Arc::new(Mutex::new(Vec::new()));
    let host = HostToolHost::new(Box::new(Loop(Session::default())), Arc::new(Writes(Arc::clone(&applied))));
    assert!(host.call("security.status", &json!({}), false).await.ok);
    assert!(!host.needs_approval("security.status") && host.needs_approval("file.openDemoProject"));
    let r = host.call("file.openDemoProject", &json!({}), false).await;
    assert!(!r.ok && r.error.as_deref().is_some_and(|e| e.starts_with(TOOL_DENIED)), "{r:?}");
    assert!(applied.lock().unwrap().is_empty(), "nothing applied without the approval");
    assert!(host.call("file.openDemoProject", &json!({}), true).await.ok);
    assert_eq!(*applied.lock().unwrap(), vec!["file.openDemoProject".to_owned()]);
    let r = host.call("expr.approve", &json!({}), true).await;
    assert!(!r.ok, "a human_only command is refused even with approval");
    assert_eq!(applied.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_dead_host_is_a_failed_result_not_a_panic() {
    struct Dead;
    impl HostLink for Dead {
        fn exchange(&mut self, _: &Request) -> io::Result<Reply> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "gone"))
        }
    }
    let host = HostToolHost::new(Box::new(Dead), Arc::new(Writes(Arc::default())));
    let r = host.call("security.status", &json!({}), false).await;
    assert!(!r.ok && r.error.as_deref().is_some_and(|e| e.contains("gone")), "{r:?}");
}

#[test]
fn the_pipe_link_round_trips_through_serve() {
    let mut s = Session::default();
    let mut out = Vec::new();
    serve(&mut s, &b"{\"id\":7,\"tool\":\"security.status\",\"input\":{}}\n"[..], &mut out).expect("serve");
    let mut link = PipeLink::new(Vec::new(), io::BufReader::new(&out[..]));
    let reply = link.exchange(&request(7, "security.status")).expect("exchange");
    assert!(matches!(reply, Reply::Result { id: 7, result } if result.ok));
}
