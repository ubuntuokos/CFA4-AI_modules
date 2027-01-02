//! F3: forgery, version conflict and permission tests of surface actions, and
//! the snapshot that `ai.surface` keeps.

use cfa4_agent_ui::action::{ActionError, Gesture, Interaction, Outcome, Rights, handle};
use cfa4_agent_ui::surface::{ComponentKind, Origin, SurfaceStore};
use cfa4_agent_ui::{Limits, a2ui};
use serde_json::{Value, json};

const PROJECT: &str = "0190a000-0000-7000-8000-000000000001";

fn store_with(components: Value) -> SurfaceStore {
    let origin = Origin { project_uuid: PROJECT.into(), job_id: "t-1".into(), agent: "editor-agent".into() };
    let mut store = SurfaceStore::new(origin, Limits::default());
    let create = json!({"version": "1.0", "createSurface": {"surfaceId": "s", "catalogId": "cfa4:catalog/2",
        "dataModel": {"name": "intro", "items": [{"id": 7}, {"id": 8}], "gain": 1}, "components": components}});
    a2ui::apply(&mut store, &serde_json::to_vec(&create).expect("json")).expect("create");
    store
}

fn button(id: &str, event: Value) -> Value {
    json!({"id": id, "component": "Button", "child": "label", "action": {"event": event}})
}

fn form() -> SurfaceStore {
    store_with(json!([
        {"id": "root", "component": "Column", "children": ["ask", "rename", "computed", "slider", "list"]},
        {"id": "label", "component": "Text", "text": "Go"},
        button("ask", json!({"name": "pick", "context": {"name": {"@path": "/name"}}})),
        button("rename", json!({"name": "cfa4.command", "context": {"command": "bin.rename", "input": {"name": {"@path": "/name"}}}})),
        button("computed", json!({"name": "cfa4.command", "context": {"command": {"@path": "/name"}}})),
        {"id": "slider", "component": "Slider", "max": 10, "value": {"@path": "/gain"}},
        {"id": "list", "component": "List", "children": {"componentId": "row", "path": "/items"}},
        button("row", json!({"name": "open", "context": {"id": {"@path": "id"}}})),
        button("orphan", json!({"name": "hidden"})),
    ]))
}

fn act(store: &mut SurfaceStore, component: &str, scope: &str, gesture: Gesture) -> Result<Outcome, ActionError> {
    let version = store.surface("s").expect("surface").version;
    let commands = vec!["bin.rename".to_owned()];
    let interaction = Interaction { surface_id: "s".into(), version, component_id: component.into(), scope: scope.into(), gesture };
    handle(store, &interaction, Rights { project_uuid: PROJECT, commands: &commands })
}

#[test]
fn a_press_asks_and_never_approves() {
    let mut store = form();
    let Outcome::Agent { job_id, name, context, .. } = act(&mut store, "ask", "", Gesture::Press).expect("agent") else { panic!("agent message") };
    assert_eq!((job_id.as_str(), name.as_str(), &context["name"]), ("t-1", "pick", &json!("intro")));
    let Outcome::Command { command, input, .. } = act(&mut store, "rename", "", Gesture::Press).expect("command") else { panic!("command request") };
    assert_eq!((command.as_str(), &input["name"]), ("bin.rename", &json!("intro")));
}

#[test]
fn the_agent_gives_no_more_rights_than_it_has() {
    let mut store = form();
    let interaction = Interaction { surface_id: "s".into(), version: 1, component_id: "rename".into(), scope: String::new(), gesture: Gesture::Press };
    let none: Vec<String> = Vec::new();
    assert!(matches!(handle(&mut store, &interaction, Rights { project_uuid: PROJECT, commands: &none }), Err(ActionError::Forbidden(_))));
    let all = vec!["bin.rename".to_owned()];
    assert!(matches!(handle(&mut store, &interaction, Rights { project_uuid: "other", commands: &all }), Err(ActionError::Forbidden(_))));
    // A command name taken from the data model is not a literal.
    assert!(matches!(act(&mut store, "computed", "", Gesture::Press), Err(ActionError::Forbidden(_))));
}

#[test]
fn an_old_version_is_refused() {
    let mut store = form();
    let seen = store.surface("s").expect("surface").version;
    let update = json!({"version": "1.0", "updateDataModel": {"surfaceId": "s", "path": "/name", "value": "other"}});
    a2ui::apply(&mut store, &serde_json::to_vec(&update).expect("json")).expect("update");
    let interaction = Interaction { surface_id: "s".into(), version: seen, component_id: "rename".into(), scope: String::new(), gesture: Gesture::Press };
    let all = vec!["bin.rename".to_owned()];
    assert_eq!(handle(&mut store, &interaction, Rights { project_uuid: PROJECT, commands: &all }), Err(ActionError::Stale { current: seen + 1 }));
}

#[test]
fn only_what_is_drawn_can_be_used() {
    let mut store = form();
    assert!(matches!(act(&mut store, "row", "/items/1", Gesture::Press), Ok(Outcome::Agent { context, .. }) if context["id"] == json!(8)));
    for (component, scope) in [("row", "/items/2"), ("row", ""), ("orphan", ""), ("missing", "")] {
        assert_eq!(act(&mut store, component, scope, Gesture::Press), Err(ActionError::Unknown), "{component} {scope}");
    }
    assert_eq!(act(&mut store, "label", "", Gesture::Press), Err(ActionError::Invalid));
}

#[test]
fn an_input_changes_only_its_own_kind_of_value() {
    let mut store = form();
    for bad in [json!("5"), json!(11), json!(-1)] {
        assert_eq!(act(&mut store, "slider", "", Gesture::Change(bad)), Err(ActionError::Invalid));
    }
    assert_eq!(act(&mut store, "slider", "", Gesture::Press), Err(ActionError::Invalid));
    assert_eq!(act(&mut store, "slider", "", Gesture::Change(json!(5))), Ok(Outcome::Local { version: 2 }));
    assert_eq!(store.surface("s").expect("surface").resolve("", "/gain"), Some(&json!(5)));
}

#[test]
fn media_takes_project_assets_only() {
    let urls = ["https://example.com/a.png", "file:///etc/passwd", "cfa4-asset:../x", "cfa4-asset:"];
    let mut components = vec![json!({"id": "root", "component": "Column", "children": []}), json!({"id": "ok", "component": "Image", "url": "cfa4-asset:a-1"})];
    components.extend(urls.iter().enumerate().map(|(i, url)| json!({"id": format!("bad{i}"), "component": "Video", "url": url})));
    components.push(json!({"id": "bound", "component": "AudioPlayer", "url": {"@path": "/name"}}));
    let store = store_with(Value::Array(components));
    for component in store.surface("s").expect("surface").components() {
        let carded = matches!(component.kind, ComponentKind::ErrorCard { .. });
        assert_eq!(carded, component.id.starts_with("bad") || component.id == "bound", "{}", component.id);
    }
}

#[test]
fn a_snapshot_comes_back_with_its_version_and_is_checked_again() {
    let mut store = form();
    act(&mut store, "slider", "", Gesture::Change(json!(5))).expect("change");
    let surface = store.surface("s").expect("surface");
    let snapshot = surface.snapshot();
    let mut restored = SurfaceStore::new(surface.origin.clone(), Limits::default());
    assert_eq!(restored.restore(&snapshot).expect("restore").version, Some(2));
    assert_eq!(restored.surface("s").expect("surface").snapshot(), snapshot);
    assert!(restored.restore(&snapshot).is_err(), "already there");

    let mut forged = snapshot;
    forged["surfaceId"] = json!("f");
    forged["components"][1] = json!({"id": "label", "component": "TextField", "label": "Key", "value": "", "variant": "obscured"});
    restored.restore(&forged).expect("restore");
    let card = restored.surface("f").expect("surface").component("label").expect("component");
    assert!(matches!(card.kind, ComponentKind::ErrorCard { .. }));
    assert!(restored.restore(&json!({"surfaceId": "g", "components": []})).is_err(), "no version");
}
