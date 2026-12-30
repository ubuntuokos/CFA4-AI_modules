//! Generated surfaces travel in the AG-UI stream as a `CUSTOM` event in the
//! CFA4 namespace, versioned (plan 5A). The value is one A2UI message.

use serde_json::Value;

use crate::agui::Event;

/// The `CUSTOM` event name of an A2UI 1.0 message.
pub const SURFACE_EVENT: &str = "cfa4.ui.a2ui.v1";

pub fn wrap(message: Value) -> Event {
    Event::Custom { name: SURFACE_EVENT.into(), value: message, subagent_run_id: None, timestamp: None, raw_event: None, metadata: None }
}

/// The A2UI message of an event, when it carries one.
pub fn unwrap_surface(event: &Event) -> Option<&Value> {
    match event {
        Event::Custom { name, value, .. } if name == SURFACE_EVENT => Some(value),
        _ => None,
    }
}
