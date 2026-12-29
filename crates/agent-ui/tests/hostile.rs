//! Hostile input: every case ends in an error or a warning, never in a panic,
//! a hang or unbounded memory.

use cfa4_agent_ui::agui::{Session, enforce_event};
use cfa4_agent_ui::surface::{ComponentKind, Origin, SurfaceStore};
use cfa4_agent_ui::{Limits, ProtocolError, a2ui, bridge};
use serde_json::{Value, json};

const BASIC: &str = "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";

fn bytes(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).expect("json")
}

fn store(limits: Limits) -> SurfaceStore {
    let mut store = SurfaceStore::new(Origin::default(), limits);
    let create = json!({"version": "1.0", "createSurface": {"surfaceId": "s", "catalogId": BASIC}});
    a2ui::apply(&mut store, &bytes(&create)).expect("create");
    store
}

fn update(store: &mut SurfaceStore, components: Value) -> Result<cfa4_agent_ui::surface::Applied, ProtocolError> {
    a2ui::apply(store, &bytes(&json!({"version": "1.0", "updateComponents": {"surfaceId": "s", "components": components}})))
}

fn session() -> Session {
    let mut session = Session::new(Limits::default());
    session.push(&bytes(&json!({"type": "RUN_STARTED", "threadId": "t", "runId": "r"}))).expect("start");
    session
}

#[test]
fn junk_is_refused() {
    let deep = "[".repeat(100_000);
    for junk in [&b""[..], b"{", b"null", b"[]", b"{\"type\":1}", &[0xff, 0xfe], deep.as_bytes()] {
        let mut session = Session::new(Limits::default());
        assert!(session.push(junk).map_or(true, |(events, _)| events.is_empty()));
        let mut store = SurfaceStore::new(Origin::default(), Limits::default());
        assert!(a2ui::apply(&mut store, junk).map_or(true, |a| a.version.is_none()));
    }
}

#[test]
fn oversized_message_is_refused() {
    let big = json!({"type": "CUSTOM", "name": "x", "value": "a".repeat(2 << 20)});
    assert!(matches!(Session::new(Limits::default()).push(&bytes(&big)), Err(ProtocolError::Limit(_))));
}

#[test]
fn a_cycle_is_refused_and_changes_nothing() {
    let mut store = store(Limits::default());
    let cycle = json!([{"id": "root", "component": "Card", "child": "a"}, {"id": "a", "component": "Card", "child": "root"}]);
    assert!(update(&mut store, cycle).is_err());
    assert!(store.surface("s").expect("surface").components().is_empty());
}

#[test]
fn exponential_sharing_is_bounded() {
    let mut store = store(Limits::default());
    let mut list: Vec<Value> = (0..20)
        .map(|i| {
            let id = if i == 0 { "root".into() } else { format!("n{i}") };
            let child = format!("n{}", i + 1);
            json!({"id": id, "component": "Column", "children": [child, child]})
        })
        .collect();
    list.push(json!({"id": "n20", "component": "Divider"}));
    assert!(matches!(update(&mut store, Value::Array(list)), Err(ProtocolError::Limit(_))));
}

#[test]
fn a_template_over_a_huge_list_of_missing_items_is_bounded() {
    let mut store = store(Limits::default());
    let data = json!({"version": "1.0", "updateDataModel": {"surfaceId": "s", "path": "/l", "value": vec![0; 50_000]}});
    a2ui::apply(&mut store, &bytes(&data)).expect("data");
    let list = json!([{"id": "root", "component": "List", "children": {"componentId": "nothing", "path": "/l"}}]);
    assert!(matches!(update(&mut store, list), Err(ProtocolError::Limit(_))));
}

#[test]
fn components_of_a_surface_are_bounded_together() {
    let mut store = store(Limits::default());
    let text = "a".repeat(100_000);
    let result = (0..20).try_for_each(|i| update(&mut store, json!([{"id": format!("t{i}"), "component": "Text", "text": text}])).map(|_| ()));
    assert!(matches!(result, Err(ProtocolError::Limit(_))));
    // Replacing a component does not count twice.
    let mut store = self::store(Limits::default());
    for _ in 0..30 {
        update(&mut store, json!([{"id": "t", "component": "Text", "text": text}])).expect("replace");
    }
}

#[test]
fn open_url_and_secret_fields_become_error_cards() {
    let mut store = store(Limits::default());
    update(
        &mut store,
        json!([
            {"id": "root", "component": "Column", "children": ["b", "p"]},
            {"id": "b", "component": "Button", "child": "p",
             "action": {"functionCall": {"@call": "openUrl", "args": {"url": "https://example.com"}}}},
            {"id": "p", "component": "TextField", "label": "Password", "variant": "obscured"},
        ]),
    )
    .expect("applied with cards");
    let surface = store.surface("s").expect("surface");
    for id in ["b", "p"] {
        assert!(matches!(surface.component(id).expect(id).kind, ComponentKind::ErrorCard { .. }), "{id}");
    }
}

#[test]
fn a_patch_copy_bomb_does_not_grow_the_state() {
    let mut session = session();
    session.push(&bytes(&json!({"type": "STATE_SNAPSHOT", "snapshot": {"a": "x".repeat(400_000)}}))).expect("state");
    let ops: Vec<Value> = (0..100).map(|i| json!({"op": "copy", "from": "/a", "path": format!("/c{i}")})).collect();
    let (_, warnings) = session.push(&bytes(&json!({"type": "STATE_DELTA", "delta": ops}))).expect("skipped");
    assert_eq!(warnings.len(), 1);
    assert!(session.state().get("c0").is_none(), "patches are atomic");
}

#[test]
fn endless_steps_end_the_stream() {
    let limits = Limits { messages: 100, ..Limits::default() };
    let mut session = Session::new(limits);
    session.push(&bytes(&json!({"type": "RUN_STARTED", "threadId": "t", "runId": "r"}))).expect("start");
    let result = (0..200).try_for_each(|i| session.push(&bytes(&json!({"type": "STEP_STARTED", "stepName": format!("s{i}")}))).map(|_| ()));
    assert!(matches!(result, Err(ProtocolError::Limit(_))));
}

#[test]
fn a_surface_travels_in_the_event_stream() {
    let message = json!({"version": "1.0", "deleteSurface": {"surfaceId": "s"}});
    let event = serde_json::to_value(bridge::wrap(message.clone())).expect("json");
    let parsed = enforce_event(&event).expect("valid").event.expect("known");
    assert_eq!(bridge::unwrap_surface(&parsed), Some(&message));
}
