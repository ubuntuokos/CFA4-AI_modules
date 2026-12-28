//! Canonical capability ids from `docs/ai/capability-map.toml` (N1, FINAL 1.3 §6.1 / §7.1).
//!
//! Routing decides only by the SDK `capability.id`. A dotted or short name counts only when the
//! map assigns it to exactly one id. A name with no mapping is not selectable; the router does
//! not guess. `[non_audio]` aliases have no `capability.id` yet, so they stay unmapped.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Packaged capability map. The L2 crate reads the data file; it does not call a model router.
pub const CAPABILITY_MAP: &str = include_str!("../../../docs/ai/capability-map.toml");

#[derive(Debug, Clone, PartialEq, Eq)]
enum MapState {
    Ready(HashMap<String, String>),
    Invalid,
}

fn parse_map(text: &str) -> MapState {
    let Ok(table) = text.parse::<toml::Table>() else {
        return MapState::Invalid;
    };
    let mut by_name: HashMap<String, String> = HashMap::new();
    let Some(rows) = table.get("capability").and_then(toml::Value::as_array) else {
        return MapState::Invalid;
    };
    for row in rows {
        let Some(id) = row.get("id").and_then(toml::Value::as_str) else {
            return MapState::Invalid;
        };
        if id.is_empty() {
            return MapState::Invalid;
        }
        if !insert_unique(&mut by_name, id, id) {
            return MapState::Invalid;
        }
        let Some(aliases) = row.get("aliases").and_then(toml::Value::as_array) else {
            return MapState::Invalid;
        };
        for alias in aliases {
            let Some(alias) = alias.as_str() else {
                return MapState::Invalid;
            };
            if alias.is_empty() || !insert_unique(&mut by_name, alias, id) {
                return MapState::Invalid;
            }
        }
    }
    MapState::Ready(by_name)
}

fn insert_unique(map: &mut HashMap<String, String>, name: &str, id: &str) -> bool {
    match map.get(name) {
        Some(existing) if existing != id => false,
        Some(_) => true,
        None => {
            map.insert(name.to_owned(), id.to_owned());
            true
        }
    }
}

fn packaged() -> &'static MapState {
    static MAP: OnceLock<MapState> = OnceLock::new();
    MAP.get_or_init(|| parse_map(CAPABILITY_MAP))
}

/// Canonical `capability.id` for `name`, or `None` when the map does not assign exactly one id.
pub fn canonical_capability_id(name: &str) -> Option<String> {
    match packaged() {
        MapState::Ready(map) => map.get(name).cloned(),
        MapState::Invalid => None,
    }
}

/// True when `name` resolves to a canonical id.
pub fn is_mapped_capability(name: &str) -> bool {
    canonical_capability_id(name).is_some()
}

#[cfg(test)]
mod tests {
    use super::{MapState, canonical_capability_id, parse_map};

    #[test]
    fn aliases_and_canonical_ids_resolve_and_unmapped_names_do_not() {
        assert_eq!(canonical_capability_id("AU-024").as_deref(), Some("AU-024"));
        assert_eq!(canonical_capability_id("audio.cleanup").as_deref(), Some("AU-024"));
        assert_eq!(canonical_capability_id("audio.clean").as_deref(), Some("AU-024"));
        assert_eq!(canonical_capability_id("editorial.plan"), None);
        assert_eq!(canonical_capability_id("media.asset.analyze"), None);
        assert_eq!(canonical_capability_id("media.delivery"), None);
    }

    #[test]
    fn an_alias_that_maps_to_two_ids_invalidates_the_map() {
        let text = r#"
[[capability]]
id = "AU-001"
aliases = ["audio.shared"]
[[capability]]
id = "AU-002"
aliases = ["audio.shared"]
"#;
        assert_eq!(parse_map(text), MapState::Invalid);
    }
}
