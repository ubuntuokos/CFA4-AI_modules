//! The pinned AG-UI 1.0 conformance streams and schema fixtures (MIT, see
//! `data/LICENSE-ag-ui` and the reused code register in `docs/licensing.md`).

use cfa4_agent_ui::agui::{self, Event, Session};
use cfa4_agent_ui::{Limits, ProtocolError};
use serde_json::{Map, Value};

fn load(text: &str) -> Map<String, Value> {
    serde_json::from_str(text).expect("test data")
}

/// Fixtures of the TypeScript client's translators for retired, pre-1.0
/// shapes. CFA4 speaks 1.0 only (plan 5A.1).
const LEGACY: &[&str] =
    &["era-0-0-39-flattens-content", "era-0-0-45-thinking-translated", "era-0-0-47-upgrades-binary-content", "era-0-0-57-subagent-dropped-with-warning"];

/// Every key of `want` is in `got`; arrays have the same length.
fn subset(want: &Value, got: &Value) -> bool {
    match (want, got) {
        (Value::Object(w), Value::Object(g)) => w.iter().all(|(k, v)| g.get(k).is_some_and(|g| subset(v, g))),
        (Value::Array(w), Value::Array(g)) => w.len() == g.len() && w.iter().zip(g).all(|(w, g)| subset(w, g)),
        _ => want == got,
    }
}

fn at<'a>(events: &'a [Value], path: &str) -> Option<&'a Value> {
    let mut parts = path.split('.');
    let first = events.get(parts.next()?.parse::<usize>().ok()?)?;
    parts.try_fold(first, |v, p| match v {
        Value::Array(a) => a.get(p.parse::<usize>().ok()?),
        v => v.get(p),
    })
}

fn run(name: &str, fixture: &Value) {
    let expect = &fixture["expect"];
    let initial = fixture["input"]["messages"].as_array().cloned().unwrap_or_default();
    let mut session = Session::with_messages(Limits::default(), initial).expect(name);
    let (mut events, mut warnings, mut error, mut run_error) = (Vec::new(), Vec::new(), None, None);
    for event in fixture["stream"].as_array().expect(name) {
        match session.push(&serde_json::to_vec(event).expect(name)) {
            Ok((delivered, more)) => {
                for e in &delivered {
                    if let Event::RunError { message, .. } = e {
                        run_error = Some(message.clone());
                    }
                }
                events.extend(delivered.iter().map(|e| serde_json::to_value(e).expect(name)));
                warnings.extend(more.iter().map(ToString::to_string));
            }
            Err(e) => {
                error = Some(e.to_string());
                break;
            }
        }
    }
    match expect["outcome"].as_str() {
        Some("failed") => {
            let error = error.unwrap_or_else(|| panic!("{name}: the stream was accepted"));
            // The reference states some of these in its own validator's words.
            let want = expect["errorContains"].as_str().unwrap_or_default().replace("\\\"", "\"");
            let want = match name {
                "unknown-outcome-array-fatal" => "expected object, received array".into(),
                _ => want,
            };
            assert!(error.contains(&want), "{name}: '{error}' lacks '{want}'");
        }
        _ => assert_eq!(error, None, "{name}"),
    }
    if expect["noWarnings"] == true {
        assert!(warnings.is_empty(), "{name}: {warnings:?}");
    }
    for want in expect["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        assert!(warnings.iter().any(|w| w.contains(want)), "{name}: no warning '{want}' in {warnings:?}");
    }
    let types: Vec<&str> = events.iter().filter_map(|e| e["type"].as_str()).collect();
    if let Some(want) = expect["eventTypes"].as_array() {
        assert_eq!(types, want.iter().filter_map(Value::as_str).collect::<Vec<_>>(), "{name}");
    }
    for absent in expect["eventTypesAbsent"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        assert!(!types.contains(&absent), "{name}: {absent}");
    }
    for (path, want) in expect["eventPaths"].as_object().into_iter().flatten() {
        assert_eq!(at(&events, path), Some(want), "{name}: {path}");
    }
    for path in expect["eventAbsentPaths"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        assert_eq!(at(&events, path), None, "{name}: {path}");
    }
    if let Some(count) = expect["messageCount"].as_u64() {
        assert_eq!(session.messages().len() as u64, count, "{name}: {:?}", session.messages());
    }
    if let Some(want) = expect.get("messages") {
        assert!(subset(want, &Value::Array(session.messages().to_vec())), "{name}: {:?}", session.messages());
    }
    if let Some(want) = expect.get("state") {
        assert!(subset(want, session.state()), "{name}: {}", session.state());
    }
    match &expect["runError"] {
        Value::String(want) => assert!(run_error.is_some_and(|e| e.contains(want)), "{name}"),
        Value::Bool(true) => assert!(run_error.is_some(), "{name}"),
        _ => {}
    }
}

#[test]
fn conformance_streams() {
    let streams = load(include_str!("data/agui_streams.json"));
    assert_eq!(streams.len(), 68, "the pinned corpus");
    for (name, fixture) in &streams {
        if !LEGACY.contains(&name.as_str()) {
            run(name, fixture);
        }
    }
}

/// Schema fixtures: `<Type>/valid|invalid/<case>`.
#[test]
fn schema_fixtures() {
    let fixtures = load(include_str!("data/agui_fixtures.json"));
    let (mut checked, mut failures) = (0, Vec::new());
    for (name, value) in &fixtures {
        let mut parts = name.split('/');
        let (Some(kind), Some(valid)) = (parts.next(), parts.next().map(|v| v == "valid")) else { continue };
        let result: Result<(Value, usize), ProtocolError> = if kind.ends_with("Event") {
            agui::enforce_event(value).map(|p| (p.event.map(|e| serde_json::to_value(e).expect(name)).unwrap_or_default(), p.warnings.len()))
        } else if kind == "RunAgentInput" {
            agui::enforce_run_input(value).map(|(v, w)| (v, w.len()))
        } else {
            continue;
        };
        checked += 1;
        match (valid, result) {
            (true, Ok((clean, 0))) if clean == *value => {}
            (true, other) => failures.push(format!("{name}: {other:?}")),
            // Schema-invalid but tolerated by the processing model: unknown
            // material, which must be removed with a warning.
            (false, Ok((clean, warned))) if warned == 0 || clean == *value => failures.push(format!("{name}: accepted")),
            (false, _) => {}
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(checked > 150, "{checked}");
}
