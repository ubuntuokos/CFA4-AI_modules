//! The CFA4 component catalog, version [`VERSION`]: static, not extensible at
//! run time. Round 1 is the A2UI Basic subset of the plan (section 5.2); the
//! Qt6 widgets and their tests come with the renderer (F2).

use serde_json::{Map, Value};

use crate::shape::{Field, Object, Shape, opt, req};

/// The catalog version every surface records.
pub const VERSION: &str = "1";

/// Catalog identifiers a surface may name.
pub const CATALOG_IDS: &[&str] = &["https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json", "cfa4:catalog/1"];

/// Function calls a surface may bind (`openUrl` is refused).
pub const FUNCTIONS: &[&str] =
    &["required", "regex", "length", "numeric", "email", "formatString", "formatNumber", "formatCurrency", "formatDate", "pluralize", "and", "or", "not"];

/// Components of the Basic catalog that wait for a later round: images and
/// players take project asset identifiers only.
pub const DEFERRED: &[&str] = &["Image", "Video", "AudioPlayer"];

/// Where a component refers to other components.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Child(&'static str),
    Children(&'static str),
    Tabs,
}

#[derive(Debug)]
pub struct ComponentSpec {
    pub name: &'static str,
    pub properties: &'static Object,
    pub slots: &'static [Slot],
    /// The events it can raise towards the host.
    pub events: &'static [&'static str],
}

const STR: Shape = Shape::Str;
const NUMBER: Shape = Shape::Number;
const BOOL: Shape = Shape::Bool;
const OPEN: Shape = Shape::OpenObject;
const ID: Shape = Shape::ComponentId;
const CHILDREN: Shape = Shape::ChildList;
const ACTION: Shape = Shape::Action;
const CHECKS: Shape = Shape::Checks;
const STEPS: Shape = Shape::Int { min: 1, max: 1_000_000 };
const TEXT: Shape = Shape::Dynamic(&STR);
const DYN_NUMBER: Shape = Shape::Dynamic(&NUMBER);
const DYN_BOOL: Shape = Shape::Dynamic(&BOOL);
const STRINGS: Shape = Shape::Array(&STR);
const DYN_STRINGS: Shape = Shape::Dynamic(&STRINGS);

const ICON: Shape = Shape::Enum(&[
    "accountCircle",
    "add",
    "arrowBack",
    "arrowForward",
    "attachFile",
    "calendarToday",
    "call",
    "camera",
    "check",
    "close",
    "delete",
    "download",
    "edit",
    "event",
    "error",
    "fastForward",
    "favorite",
    "favoriteOff",
    "folder",
    "help",
    "home",
    "info",
    "locationOn",
    "lock",
    "lockOpen",
    "mail",
    "menu",
    "moreVert",
    "moreHoriz",
    "notificationsOff",
    "notifications",
    "pause",
    "payment",
    "person",
    "phone",
    "photo",
    "play",
    "print",
    "refresh",
    "rewind",
    "search",
    "send",
    "settings",
    "share",
    "shoppingCart",
    "skipNext",
    "skipPrevious",
    "star",
    "starHalf",
    "starOff",
    "stop",
    "upload",
    "visibility",
    "visibilityOff",
    "volumeDown",
    "volumeMute",
    "volumeOff",
    "volumeUp",
    "warning",
]);
const ICON_NAME: Shape = Shape::Dynamic(&ICON);

const TEXT_VARIANT: Shape = Shape::Enum(&["caption", "body"]);
const ROW_JUSTIFY: Shape = Shape::Enum(&["center", "end", "spaceAround", "spaceBetween", "spaceEvenly", "start", "stretch"]);
const ALIGN: Shape = Shape::Enum(&["start", "center", "end", "stretch"]);
const AXIS: Shape = Shape::Enum(&["horizontal", "vertical"]);
const BUTTON_VARIANT: Shape = Shape::Enum(&["default", "primary", "borderless"]);
const FIELD_VARIANT: Shape = Shape::Enum(&["longText", "number", "shortText", "obscured"]);
const PICKER_VARIANT: Shape = Shape::Enum(&["multipleSelection", "mutuallyExclusive"]);
const DISPLAY: Shape = Shape::Enum(&["checkbox", "chips"]);

const TAB: Object = Object { fields: &[req("title", &TEXT), req("child", &ID)], open: false };
const TAB_SHAPE: Shape = Shape::Object(&TAB);
const TABS: Shape = Shape::Array(&TAB_SHAPE);
const OPTION: Object = Object { fields: &[req("label", &TEXT), req("value", &STR)], open: false };
const OPTION_SHAPE: Shape = Shape::Object(&OPTION);
const OPTIONS: Shape = Shape::Array(&OPTION_SHAPE);

/// The members every component may carry, followed by its own.
macro_rules! component {
    ($name:ident, $($field:expr),* $(,)?) => {
        const $name: Object = Object {
            fields: &[
                req("id", &ID),
                req("component", &STR),
                opt("@catalogId", &STR),
                opt("@accessibility", &OPEN),
                opt("@metadata", &OPEN),
                opt("weight", &NUMBER),
                $($field),*
            ] as &[Field],
            open: false,
        };
    };
}

component!(P_TEXT, req("text", &TEXT), opt("variant", &TEXT_VARIANT));
component!(P_ICON, req("name", &ICON_NAME));
component!(P_ROW, req("children", &CHILDREN), opt("justify", &ROW_JUSTIFY), opt("align", &ALIGN));
component!(P_LIST, req("children", &CHILDREN), opt("direction", &AXIS), opt("align", &ALIGN));
component!(P_CARD, req("child", &ID));
component!(P_TABS, req("tabs", &TABS));
component!(P_DIVIDER, opt("axis", &AXIS));
component!(P_MODAL, req("trigger", &ID), req("content", &ID));
component!(P_BUTTON, req("child", &ID), opt("variant", &BUTTON_VARIANT), req("action", &ACTION), opt("@checks", &CHECKS));
component!(P_CHECKBOX, req("label", &TEXT), req("value", &DYN_BOOL), opt("@checks", &CHECKS));
component!(P_TEXT_FIELD, req("label", &TEXT), req("value", &TEXT), opt("placeholder", &TEXT), opt("variant", &FIELD_VARIANT), opt("@checks", &CHECKS),);
component!(
    P_DATE_TIME,
    req("value", &TEXT),
    opt("enableDate", &BOOL),
    opt("enableTime", &BOOL),
    opt("min", &TEXT),
    opt("max", &TEXT),
    opt("label", &TEXT),
    opt("@checks", &CHECKS),
);
component!(
    P_CHOICE,
    opt("label", &TEXT),
    opt("variant", &PICKER_VARIANT),
    req("options", &OPTIONS),
    req("value", &DYN_STRINGS),
    opt("displayStyle", &DISPLAY),
    opt("filterable", &BOOL),
    opt("@checks", &CHECKS),
);
component!(P_SLIDER, opt("label", &TEXT), opt("min", &NUMBER), req("max", &NUMBER), req("value", &DYN_NUMBER), opt("steps", &STEPS), opt("@checks", &CHECKS),);

macro_rules! spec {
    ($name:literal, $props:ident, $slots:expr, $events:expr) => {
        ComponentSpec { name: $name, properties: &$props, slots: $slots, events: $events }
    };
}

/// Round 1 of the catalog.
pub const COMPONENTS: &[ComponentSpec] = &[
    spec!("Text", P_TEXT, &[], &[]),
    spec!("Icon", P_ICON, &[], &[]),
    spec!("Row", P_ROW, &[Slot::Children("children")], &[]),
    spec!("Column", P_ROW, &[Slot::Children("children")], &[]),
    spec!("List", P_LIST, &[Slot::Children("children")], &[]),
    spec!("Card", P_CARD, &[Slot::Child("child")], &[]),
    spec!("Tabs", P_TABS, &[Slot::Tabs], &[]),
    spec!("Divider", P_DIVIDER, &[], &[]),
    spec!("Modal", P_MODAL, &[Slot::Child("trigger"), Slot::Child("content")], &[]),
    spec!("Button", P_BUTTON, &[Slot::Child("child")], &["action"]),
    spec!("CheckBox", P_CHECKBOX, &[], &["change"]),
    spec!("TextField", P_TEXT_FIELD, &[], &["change"]),
    spec!("DateTimeInput", P_DATE_TIME, &[], &["change"]),
    spec!("ChoicePicker", P_CHOICE, &[], &["change"]),
    spec!("Slider", P_SLIDER, &[], &["change"]),
];

pub fn lookup(name: &str) -> Option<&'static ComponentSpec> {
    COMPONENTS.iter().find(|c| c.name == name)
}

/// Rules the shape cannot express. The error is the reason shown on the card.
pub(crate) fn check(spec: &ComponentSpec, properties: &Map<String, Value>) -> Result<(), &'static str> {
    match spec.name {
        "TextField" if properties.get("variant").and_then(Value::as_str) == Some("obscured") => Err("generated forms have no password, key or secret field"),
        "Tabs" if properties.get("tabs").and_then(Value::as_array).is_none_or(Vec::is_empty) => Err("tabs need at least one tab"),
        _ => Ok(()),
    }
}
