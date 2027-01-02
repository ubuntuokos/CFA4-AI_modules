//! The CFA4 surface model (A2UI 1.0 semantics, protocol independent): surfaces
//! holding a flat component list and a data model. Every command applies
//! completely or not at all.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::catalog::{self, ComponentSpec, Slot};
use crate::{Limits, ProtocolError, Warning, patch, shape};

/// Who made a surface.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    pub project_uuid: String,
    pub job_id: String,
    pub agent: String,
}

/// What an adapter asks of the store.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Create { surface_id: String, catalog_id: Option<String>, send_data_model: bool, data: Option<Value>, components: Vec<Value> },
    UpdateComponents { surface_id: String, components: Vec<Value> },
    UpdateData { surface_id: String, path: String, value: Value },
    Delete { surface_id: String },
}

#[derive(Clone, Debug)]
pub enum ComponentKind {
    Known(&'static ComponentSpec),
    /// Shown as an understandable error card instead of the component.
    ErrorCard {
        reason: String,
    },
}

#[derive(Clone, Debug)]
pub struct Component {
    pub id: String,
    pub kind: ComponentKind,
    /// The enforced properties (empty for an error card).
    pub properties: Map<String, Value>,
    /// The component as it arrived, for snapshots: a restore checks it again.
    wire: Value,
}

/// A reference from a component to other components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChildRef<'a> {
    One(&'a str),
    Template { component_id: &'a str, path: &'a str },
}

impl Component {
    pub fn children(&self) -> Vec<ChildRef<'_>> {
        let ComponentKind::Known(spec) = self.kind else { return Vec::new() };
        let mut out = Vec::new();
        for slot in spec.slots {
            match slot {
                Slot::Child(name) => out.extend(self.properties.get(*name).and_then(Value::as_str).map(ChildRef::One)),
                Slot::Children(name) => match self.properties.get(*name) {
                    Some(Value::Array(ids)) => out.extend(ids.iter().filter_map(Value::as_str).map(ChildRef::One)),
                    Some(Value::Object(t)) => {
                        if let (Some(component_id), Some(path)) = (t.get("componentId").and_then(Value::as_str), t.get("path").and_then(Value::as_str)) {
                            out.push(ChildRef::Template { component_id, path });
                        }
                    }
                    _ => {}
                },
                Slot::Tabs => {
                    if let Some(tabs) = self.properties.get("tabs").and_then(Value::as_array) {
                        out.extend(tabs.iter().filter_map(|t| t.get("child").and_then(Value::as_str)).map(ChildRef::One));
                    }
                }
            }
        }
        out
    }
}

#[derive(Clone, Debug)]
pub struct Surface {
    pub id: String,
    /// Raised by every change; an action against an older one is stale.
    pub version: u64,
    pub origin: Origin,
    pub catalog_version: &'static str,
    pub send_data_model: bool,
    /// The default catalog, when the surface named one CFA4 has.
    catalog_id: Option<String>,
    components: Vec<Component>,
    index: BTreeMap<String, usize>,
    /// The wire size of each component, and their sum.
    sizes: Vec<usize>,
    bytes: usize,
    data: Value,
}

/// The absolute pointer of `path` seen from `scope` (a template item).
pub fn absolute(scope: &str, path: &str) -> String {
    if path.starts_with('/') {
        path.into()
    } else if path.is_empty() || path == "." {
        scope.into()
    } else {
        format!("{scope}/{path}")
    }
}

impl Surface {
    pub fn components(&self) -> &[Component] {
        &self.components
    }

    pub fn component(&self, id: &str) -> Option<&Component> {
        self.index.get(id).and_then(|i| self.components.get(*i))
    }

    pub fn data(&self) -> &Value {
        &self.data
    }

    /// The value bound to `path` in `scope`; `None` while it has not arrived.
    pub fn resolve(&self, scope: &str, path: &str) -> Option<&Value> {
        let at = absolute(scope, path);
        let tokens: Vec<String> = patch::tokens(&at).into_iter().filter(|t| !t.is_empty()).collect();
        tokens.iter().try_fold(&self.data, |v, t| match v {
            Value::Object(o) => o.get(t),
            Value::Array(a) => a.get(t.parse::<usize>().ok()?),
            _ => None,
        })
    }

    /// Referenced components that have not arrived: drawn as placeholders.
    pub fn missing(&self) -> BTreeSet<&str> {
        let mut out: BTreeSet<&str> = self
            .components
            .iter()
            .flat_map(Component::children)
            .map(|c| match c {
                ChildRef::One(id) | ChildRef::Template { component_id: id, .. } => id,
            })
            .filter(|id| !self.index.contains_key(*id))
            .collect();
        if !self.index.contains_key("root") {
            out.insert("root");
        }
        out
    }

    /// Whether the tree, as it is drawn now, shows component `id` in `scope`
    /// (`""` outside templates).
    pub fn has_instance(&self, id: &str, scope: &str, limits: &Limits) -> bool {
        let mut budget = limits.expanded_components;
        let mut stack = vec![("root", String::new())];
        while let Some((current, at_scope)) = stack.pop() {
            let Some(left) = budget.checked_sub(1) else { return false };
            budget = left;
            let Some(component) = self.component(current) else { continue };
            if current == id && at_scope == scope {
                return true;
            }
            for child in component.children() {
                match child {
                    ChildRef::One(child) => stack.push((child, at_scope.clone())),
                    ChildRef::Template { component_id, path } => {
                        let at = absolute(&at_scope, path);
                        let items = match self.resolve(&at_scope, path) {
                            Some(Value::Array(a)) => a.len(),
                            _ => 0,
                        };
                        for i in 0..items.min(usize::try_from(budget).unwrap_or(usize::MAX)) {
                            stack.push((component_id, format!("{at}/{i}")));
                        }
                    }
                }
            }
        }
        false
    }

    /// The surface as one document, for `ai.surface`. The origin is not in it:
    /// the store keeps it in its own columns.
    pub fn snapshot(&self) -> Value {
        let mut out = Map::new();
        out.insert("surfaceId".into(), self.id.clone().into());
        out.insert("version".into(), self.version.into());
        out.insert("catalogVersion".into(), self.catalog_version.into());
        if let Some(catalog) = &self.catalog_id {
            out.insert("catalogId".into(), catalog.clone().into());
        }
        out.insert("sendDataModel".into(), self.send_data_model.into());
        out.insert("components".into(), self.components.iter().map(|c| c.wire.clone()).collect::<Vec<_>>().into());
        out.insert("dataModel".into(), self.data.clone());
        Value::Object(out)
    }

    /// Walk the tree as the renderer will instantiate it, refusing cycles,
    /// excessive depth and excessive expansion (shared children and templates
    /// multiply).
    fn check_tree(&self, limits: &Limits) -> Result<(), ProtocolError> {
        let mut budget = limits.expanded_components;
        self.visit("root", "", &mut Vec::new(), &mut budget, limits)
    }

    fn visit<'a>(&'a self, id: &'a str, scope: &str, stack: &mut Vec<&'a str>, budget: &mut u64, limits: &Limits) -> Result<(), ProtocolError> {
        // Charged before the lookup, so repeated missing children are bounded.
        *budget = budget.checked_sub(1).ok_or(ProtocolError::Limit("expanded components"))?;
        let Some(component) = self.component(id) else { return Ok(()) };
        if stack.contains(&id) {
            return Err(ProtocolError::sequence(format!("component '{id}' contains itself")));
        }
        if stack.len() >= limits.depth {
            return Err(ProtocolError::Limit("component depth"));
        }
        stack.push(id);
        for child in component.children() {
            match child {
                ChildRef::One(child) => self.visit(child, scope, stack, budget, limits)?,
                ChildRef::Template { component_id, path } => {
                    let at = absolute(scope, path);
                    let items = match self.resolve(scope, path) {
                        Some(Value::Array(a)) => a.len(),
                        _ => 0,
                    };
                    // Once even without data, so a cycle cannot hide behind it.
                    for i in 0..items.max(1) {
                        self.visit(component_id, &format!("{at}/{i}"), stack, budget, limits)?;
                    }
                }
            }
        }
        stack.pop();
        Ok(())
    }

    fn upsert(&mut self, wire: &Value, limits: &Limits, warnings: &mut Vec<Warning>) -> Result<(), ProtocolError> {
        let id = wire.get("id").and_then(Value::as_str).filter(|id| shape::is_identifier(id));
        let id = id.ok_or_else(|| ProtocolError::malformed("/components", "a component needs a valid id"))?.to_owned();
        // All components of a surface together are bounded like its data.
        let size = patch::measure(wire, limits.document_bytes, limits.depth).ok_or(ProtocolError::Limit("component"))?;
        let slot = self.index.get(&id).copied();
        let replaced = slot.and_then(|i| self.sizes.get(i)).copied().unwrap_or(0);
        self.bytes = self.bytes.saturating_sub(replaced).saturating_add(size);
        if self.bytes > limits.document_bytes {
            return Err(ProtocolError::Limit("components size"));
        }
        let component = self.build(&id, wire, warnings);
        match slot.and_then(|i| self.components.get_mut(i).zip(self.sizes.get_mut(i))) {
            Some((old, old_size)) => (*old, *old_size) = (component, size),
            None => {
                if self.components.len() >= limits.components {
                    return Err(ProtocolError::Limit("components"));
                }
                self.index.insert(id, self.components.len());
                self.components.push(component);
                self.sizes.push(size);
            }
        }
        Ok(())
    }

    fn build(&self, id: &str, wire: &Value, warnings: &mut Vec<Warning>) -> Component {
        let card = |reason: String, warnings: &mut Vec<Warning>| {
            warnings.push(Warning(format!("component '{id}': {reason}")));
            Component { id: id.into(), kind: ComponentKind::ErrorCard { reason }, properties: Map::new(), wire: wire.clone() }
        };
        let Some(name) = wire.get("component").and_then(Value::as_str) else {
            return card("no component type".into(), warnings);
        };
        let name: String = name.chars().take(64).collect();
        match wire.get("@catalogId").and_then(Value::as_str) {
            Some(own) if !catalog::CATALOG_IDS.contains(&own) => return card("unknown catalog".into(), warnings),
            None if self.catalog_id.is_none() => return card("no known catalog".into(), warnings),
            _ => {}
        }
        let Some(spec) = catalog::lookup(&name) else { return card(format!("unknown component {name}"), warnings) };
        let at = format!("/components/{id}");
        match shape::enforce(wire, &shape::Shape::Object(spec.properties), &at, warnings) {
            Ok(Some(Value::Object(properties))) => match catalog::check(spec, &properties) {
                Ok(()) => Component { id: id.into(), kind: ComponentKind::Known(spec), properties, wire: wire.clone() },
                Err(reason) => card(reason.into(), warnings),
            },
            Ok(_) => card("unrecognised value".into(), warnings),
            Err(error) => card(error.to_string(), warnings),
        }
    }
}

/// What a command did.
#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
    pub surface_id: String,
    /// `None` when the surface is gone.
    pub version: Option<u64>,
    pub warnings: Vec<Warning>,
}

/// The surfaces of one session.
#[derive(Debug, Default)]
pub struct SurfaceStore {
    limits: Limits,
    origin: Origin,
    surfaces: BTreeMap<String, Surface>,
}

impl SurfaceStore {
    pub fn new(origin: Origin, limits: Limits) -> Self {
        Self { limits, origin, surfaces: BTreeMap::new() }
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    pub fn surface(&self, id: &str) -> Option<&Surface> {
        self.surfaces.get(id)
    }

    pub fn surfaces(&self) -> impl Iterator<Item = &Surface> {
        self.surfaces.values()
    }

    /// Bring a stored [`Surface::snapshot`] back. It is untrusted like any
    /// message: every component is checked against today's catalog. The
    /// version stays, so an action against an older one is still stale.
    pub fn restore(&mut self, snapshot: &Value) -> Result<Applied, ProtocolError> {
        let bad = |reason: &str| ProtocolError::malformed("/snapshot", reason);
        let text = |name: &str| snapshot.get(name).and_then(Value::as_str).map(str::to_owned);
        let version = snapshot.get("version").and_then(Value::as_u64).filter(|v| *v > 0).ok_or_else(|| bad("no version"))?;
        let mut applied = self.apply(Command::Create {
            surface_id: text("surfaceId").ok_or_else(|| bad("no surfaceId"))?,
            catalog_id: text("catalogId"),
            send_data_model: snapshot.get("sendDataModel").and_then(Value::as_bool).unwrap_or(false),
            data: snapshot.get("dataModel").cloned(),
            components: snapshot.get("components").and_then(Value::as_array).cloned().ok_or_else(|| bad("no components"))?,
        })?;
        if let Some(surface) = self.surfaces.get_mut(&applied.surface_id) {
            surface.version = version;
            applied.version = Some(version);
        }
        Ok(applied)
    }

    pub fn apply(&mut self, command: Command) -> Result<Applied, ProtocolError> {
        let limits = self.limits;
        let mut warnings = Vec::new();
        let (surface_id, mut surface) = match &command {
            Command::Delete { surface_id } => {
                self.surfaces.remove(surface_id);
                return Ok(Applied { surface_id: surface_id.clone(), version: None, warnings });
            }
            Command::Create { surface_id, catalog_id, send_data_model, .. } => {
                if surface_id.is_empty() || surface_id.len() > 256 {
                    return Err(ProtocolError::malformed("/surfaceId", "empty or too long"));
                }
                if self.surfaces.contains_key(surface_id) {
                    return Err(ProtocolError::sequence(format!("surface '{surface_id}' already exists")));
                }
                if self.surfaces.len() >= limits.surfaces {
                    return Err(ProtocolError::Limit("surfaces"));
                }
                let known = catalog_id.as_ref().filter(|c| catalog::CATALOG_IDS.contains(&c.as_str()));
                if catalog_id.is_some() && known.is_none() {
                    warnings.push(Warning("the surface names a catalog CFA4 does not have".into()));
                }
                let surface = Surface {
                    id: surface_id.clone(),
                    version: 0,
                    origin: self.origin.clone(),
                    catalog_version: catalog::VERSION,
                    send_data_model: *send_data_model,
                    catalog_id: known.cloned(),
                    components: Vec::new(),
                    index: BTreeMap::new(),
                    sizes: Vec::new(),
                    bytes: 0,
                    data: Value::Object(Map::new()),
                };
                (surface_id.clone(), surface)
            }
            Command::UpdateComponents { surface_id, .. } | Command::UpdateData { surface_id, .. } => {
                let surface = self.surfaces.get(surface_id);
                let surface = surface.ok_or_else(|| ProtocolError::sequence(format!("no surface '{surface_id}'")))?;
                (surface_id.clone(), surface.clone())
            }
        };
        match command {
            Command::Create { data, components, .. } => {
                // Data first, so components bind against it.
                if let Some(data) = data {
                    patch::measure(&data, limits.document_bytes, limits.depth).ok_or(ProtocolError::Limit("data model"))?;
                    surface.data = data;
                }
                components.iter().try_for_each(|c| surface.upsert(c, &limits, &mut warnings))?;
            }
            Command::UpdateComponents { components, .. } => {
                components.iter().try_for_each(|c| surface.upsert(c, &limits, &mut warnings))?;
            }
            Command::UpdateData { path, value, .. } => {
                patch::set(&mut surface.data, &path, &value, &limits).map_err(|e| match e {
                    patch::PatchError::Limit => ProtocolError::Limit("data model"),
                    e => ProtocolError::malformed("/updateDataModel/path", e.to_string()),
                })?;
            }
            Command::Delete { .. } => {}
        }
        surface.check_tree(&limits)?;
        surface.version = surface.version.saturating_add(1);
        let version = Some(surface.version);
        self.surfaces.insert(surface_id.clone(), surface);
        Ok(Applied { surface_id, version, warnings })
    }
}
