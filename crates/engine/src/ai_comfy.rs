//! `ai.comfy.repair` (CFA4-COMFYUI-001 CU-F2): compares the managed ComfyUI directory with the
//! approved pin and puts back what differs. It downloads nothing and approves nothing.

use std::path::Path;

use cfa4_ai_comfy::install::Layout;
use cfa4_ai_comfy::repair::repair;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, str_p};
use crate::{Result, Session};

const C: &str = "ai.comfy.repair";

fn run_repair(_: &mut Session, p: &Value) -> Result<Value> {
    let dir = str_p(p, "dir").filter(|d| Path::new(d).is_absolute()).ok_or_else(|| bad(C, "`dir` (the absolute path of the chosen directory) is required"))?;
    let report = repair(&Layout::new(dir)).map_err(|e| bad(C, e.to_string()))?;
    Ok(json!(report))
}

pub fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: C,
        label: "Repair Managed ComfyUI",
        menu: &[],
        shortcut: None,
        params: r#"{"dir":str}"#,
        enabled: always,
        run: run_repair,
        journal: false,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_refuses_a_directory_without_an_install() {
        let mut s = Session::default();
        assert!(s.execute(C, json!({})).is_err());
        assert!(s.execute(C, json!({"dir": "relative"})).is_err());
        assert!(s.execute(C, json!({"dir": "/nonexistent-cfa4-comfy"})).is_err());
    }
}
