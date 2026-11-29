//! Camera RAW adapters as engine commands (plan CFA4-PROCODEC-002 11.1).
//!
//! - `rawAdapter.list`: the adapter programs found (`$CFA4_RAW_ADAPTER_DIR`, else
//!   `/usr/lib/cfa4/raw-adapters`): files named `cfa4-raw-<name>-adapter`.
//! - `rawAdapter.probe {adapter, path, settings?}`: starts the adapter, opens the clip and returns
//!   its info (size, bits, rate, frames, time code, reel, colour label), then stops the adapter.
//!
//! The adapter is a separate program (`cfa4-rawadapter`); a crash or hang of it is an error of the
//! command. Adapters are looked up only in the adapter directory, never on `PATH`.

use std::path::PathBuf;
use std::time::Duration;

use cfa4_rawadapter::host::{AdapterSpec, RawClip};
use serde_json::{Value, json};

use crate::Result;
use crate::Session;
use crate::commands::{CommandSpec, always, bad};

pub(crate) fn adapter_dir() -> PathBuf {
    std::env::var_os("CFA4_RAW_ADAPTER_DIR").map_or_else(|| PathBuf::from("/usr/lib/cfa4/raw-adapters"), PathBuf::from)
}

/// `cfa4-raw-<name>-adapter` -> `name`.
fn adapter_name(file: &str) -> Option<&str> {
    let n = file.strip_prefix("cfa4-raw-")?.strip_suffix("-adapter")?;
    (!n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then_some(n)
}

fn list(_: &mut Session, _: &Value) -> Result<Value> {
    let dir = adapter_dir();
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .filter_map(std::result::Result::ok)
        .filter(|e| e.path().is_file())
        .filter_map(|e| adapter_name(&e.file_name().to_string_lossy()).map(str::to_string))
        .collect();
    names.sort();
    Ok(json!({"dir": dir.display().to_string(), "adapters": names}))
}

fn probe(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "rawAdapter.probe";
    let name = p.get("adapter").and_then(Value::as_str).ok_or_else(|| bad(CMD, "adapter: the adapter name is required"))?;
    let path = p.get("path").and_then(Value::as_str).ok_or_else(|| bad(CMD, "path: the clip is required"))?;
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || name.is_empty() {
        return Err(bad(CMD, format!("adapter: {name} is not an adapter name")));
    }
    let settings: Vec<(String, String)> = match p.get("settings") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(m)) => m.iter().map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string))).collect(),
        Some(_) => return Err(bad(CMD, "settings: an object of key / value pairs")),
    };
    let program = adapter_dir().join(format!("cfa4-raw-{name}-adapter"));
    if !program.is_file() {
        return Err(bad(CMD, format!("adapter {name} is not installed in {}", adapter_dir().display())));
    }
    let mut spec = AdapterSpec::new(program);
    spec.timeout = Duration::from_secs(60);
    let clip = RawClip::open(&spec, path, &settings).map_err(|e| bad(CMD, e.to_string()))?;
    let i = clip.info();
    Ok(json!({
        "adapter": clip.adapter_name(),
        "adapterVersion": clip.adapter_version(),
        "width": i.width, "height": i.height, "bits": i.bits,
        "fpsNum": i.fps_num, "fpsDen": i.fps_den, "frames": i.frames,
        "timecode": i.timecode, "reel": i.reel, "clip": i.clip, "colour": i.colour,
    }))
}

pub(crate) fn commands() -> Vec<CommandSpec> {
    vec![
        CommandSpec { id: "rawAdapter.list", label: "List RAW Adapters", menu: &[], shortcut: None, params: "{}", enabled: always, run: list, journal: false },
        CommandSpec {
            id: "rawAdapter.probe",
            label: "Probe RAW Clip…",
            menu: &[],
            shortcut: None,
            params: r#"{"adapter":str,"path":str,"settings":{str:str}?}"#,
            enabled: always,
            run: probe,
            journal: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_file_names() {
        assert_eq!(adapter_name("cfa4-raw-braw-adapter"), Some("braw"));
        assert_eq!(adapter_name("cfa4-raw-mock-adapter"), Some("mock"));
        assert_eq!(adapter_name("cfa4-raw--adapter"), None);
        assert_eq!(adapter_name("cfa4-raw-a/b-adapter"), None);
        assert_eq!(adapter_name("other"), None);
    }

    #[test]
    fn probe_refuses_bad_names_and_missing_adapters() {
        let mut s = Session::default();
        assert!(probe(&mut s, &json!({"adapter": "../x", "path": "p"})).is_err());
        assert!(probe(&mut s, &json!({"adapter": "nope_zz", "path": "p"})).is_err());
        assert!(probe(&mut s, &json!({"path": "p"})).is_err());
        assert!(probe(&mut s, &json!({"adapter": "mock", "path": "p", "settings": 3})).is_err());
    }
}
