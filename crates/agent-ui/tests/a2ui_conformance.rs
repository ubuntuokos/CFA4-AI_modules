//! The pinned A2UI 1.0 Basic catalog examples and test cases (Apache-2.0, see
//! `data/LICENSE-a2ui` and the reused code register in `docs/licensing.md`).

use cfa4_agent_ui::Limits;
use cfa4_agent_ui::a2ui;
use cfa4_agent_ui::catalog::DEFERRED;
use cfa4_agent_ui::surface::{ComponentKind, Origin, SurfaceStore};
use serde_json::{Map, Value, json};

fn load(text: &str) -> Map<String, Value> {
    serde_json::from_str(text).expect("test data")
}

fn cards(store: &SurfaceStore) -> Vec<String> {
    store
        .surfaces()
        .flat_map(|s| s.components())
        .filter_map(|c| match &c.kind {
            ComponentKind::ErrorCard { reason } => Some(format!("{}: {reason}", c.id)),
            ComponentKind::Known(_) => None,
        })
        .collect()
}

/// Every official example converts; only what CFA4 defers or refuses becomes
/// an error card.
#[test]
fn basic_catalog_examples() {
    let examples = load(include_str!("data/a2ui_examples.json"));
    assert_eq!(examples.len(), 43);
    let mut unexpected = Vec::new();
    for (name, example) in &examples {
        let mut store = SurfaceStore::new(Origin::default(), Limits::default());
        for message in example["messages"].as_array().expect(name) {
            let bytes = serde_json::to_vec(message).expect(name);
            if let Err(e) = a2ui::apply(&mut store, &bytes) {
                unexpected.push(format!("{name}: {e}"));
            }
        }
        for card in cards(&store) {
            let deferred = DEFERRED.iter().any(|d| card.contains(&format!("{d} is not supported yet")));
            let secret = card.contains("password, key or secret");
            let url = card.contains("openUrl");
            if !(deferred || secret || url) {
                unexpected.push(format!("{name}: {card}"));
            }
        }
    }
    assert!(unexpected.is_empty(), "{unexpected:#?}");
}

#[test]
fn contact_form_stream() {
    let cases = load(include_str!("data/a2ui_cases.json"));
    let mut store = SurfaceStore::new(Origin::default(), Limits::default());
    let messages = cases["contact_form"].as_array().expect("jsonl");
    let (delete, rest) = messages.split_last().expect("messages");
    for message in rest {
        let applied = a2ui::apply(&mut store, &serde_json::to_vec(message).expect("json")).expect("valid");
        assert!(applied.warnings.is_empty(), "{:?}", applied.warnings);
    }
    let surface = store.surface("contact_form_1").expect("surface");
    assert_eq!(surface.version, 3);
    assert!(surface.missing().is_empty(), "{:?}", surface.missing());
    assert_eq!(surface.resolve("", "/contact/email"), Some(&json!("john.doe@example.com")));
    a2ui::apply(&mut store, &serde_json::to_vec(delete).expect("json")).expect("delete");
    assert!(store.surface("contact_form_1").is_none());
}

/// The component cases of the specification's test suite: a valid message is
/// accepted without error cards, an invalid one is rejected or carded.
#[test]
fn specification_component_cases() {
    let cases = load(include_str!("data/a2ui_cases.json"));
    let (mut checked, mut failures) = (0, Vec::new());
    for name in ["text_variants", "tabs_checks", "button_checks", "icon_checks", "checkable_components"] {
        for test in cases[name]["tests"].as_array().expect(name) {
            let (data, valid) = (&test["data"], test["valid"].as_bool().expect(name));
            // These cases are written against updateComponents alone.
            let Some(surface_id) = data["updateComponents"]["surfaceId"].as_str() else { continue };
            let mut store = SurfaceStore::new(Origin::default(), Limits::default());
            let create = json!({"version": "1.0", "createSurface": {"surfaceId": surface_id,
                "catalogId": "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json"}});
            a2ui::apply(&mut store, &serde_json::to_vec(&create).expect(name)).expect(name);
            let result = a2ui::apply(&mut store, &serde_json::to_vec(data).expect(name));
            let accepted = result.as_ref().is_ok_and(|a| a.warnings.is_empty()) && cards(&store).is_empty();
            checked += 1;
            // Deviation: custom SVG icon paths are shown as error cards
            // (docs/agent-ui.md).
            let deviation = test["description"].as_str().is_some_and(|d| d.contains("custom SVG icon"));
            if accepted != (valid && !deviation) {
                failures.push(format!("{name}: {} (valid: {valid}) -> {result:?} {:?}", test["description"], cards(&store)));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(checked > 10, "{checked}");
}
