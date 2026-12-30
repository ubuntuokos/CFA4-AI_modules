//! A LoRA adapter against its base model (CFA4-MODEL-MANAGER-001 15.3/G, ST-7). Only the PEFT
//! layout is read: `adapter_model.safetensors` and `adapter_config.json`. The check is structural,
//! from the headers: every target tensor exists in the base and the LoRA matrices fit it. It does
//! not prove that the adapter was trained on that base.

use std::collections::BTreeMap;

use serde_json::Value;

/// The two files of the PEFT layout.
pub const WEIGHTS_FILE: &str = "adapter_model.safetensors";
pub const CONFIG_FILE: &str = "adapter_config.json";
/// Largest `adapter_config.json` read.
pub const MAX_CONFIG_BYTES: usize = 1 << 20;

const PREFIX: &str = "base_model.model.";

/// What `adapter_config.json` says (its claims; only `fan_in_fan_out` changes the check).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoraConfig {
    /// The base weights are stored as `[in, out]`.
    pub fan_in_fan_out: bool,
    /// `base_model_name_or_path`, a name only.
    pub base_model_name: Option<String>,
}

fn unknown(why: &str) -> String {
    format!("unknown adapter format: {why}")
}

/// Reads a PEFT LoRA configuration.
pub fn parse_config(bytes: &[u8]) -> Result<LoraConfig, String> {
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(unknown("the configuration is too large"));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| unknown("the configuration is not JSON"))?;
    if !value.get("peft_type").and_then(Value::as_str).is_some_and(|t| t.eq_ignore_ascii_case("lora")) {
        return Err(unknown("it is not a PEFT LoRA configuration"));
    }
    Ok(LoraConfig {
        fan_in_fan_out: value.get("fan_in_fan_out").and_then(Value::as_bool).unwrap_or(false),
        base_model_name: value.get("base_model_name_or_path").and_then(Value::as_str).map(|s| s.chars().take(256).collect()),
    })
}

fn shown(name: &str) -> String {
    name.chars().take(80).flat_map(char::escape_debug).collect()
}

/// Whether the matrices `a` (down) and `b` (up) give the shape of `base`.
fn fits(a: &[u64], b: &[u64], base: &[u64], fan_in_fan_out: bool) -> bool {
    match (a, b, base) {
        ([rank_a, input], [output, rank_b], [x, y]) => {
            let (out, inp) = if fan_in_fan_out { (y, x) } else { (x, y) };
            rank_a == rank_b && output == out && input == inp
        }
        // a convolution: A = [r, in, h, w], B = [out, r, 1, 1]
        ([rank_a, input, h, w], [output, rank_b, 1, 1], [out, inp, bh, bw]) => rank_a == rank_b && output == out && input == inp && h == bh && w == bw,
        _ => false,
    }
}

/// Checks the adapter's tensors against the base model's. Returns the number of adapted layers.
pub fn check(adapter: &[(String, Vec<u64>)], base: &BTreeMap<String, Vec<u64>>, config: &LoraConfig) -> Result<usize, String> {
    let mut layers: BTreeMap<&str, (Option<&[u64]>, Option<&[u64]>)> = BTreeMap::new();
    for (name, shape) in adapter {
        let layer = name
            .strip_prefix(PREFIX)
            .and_then(|rest| rest.strip_suffix(".lora_A.weight").map(|m| (m, true)).or_else(|| rest.strip_suffix(".lora_B.weight").map(|m| (m, false))));
        let Some((module, down)) = layer else { return Err(unknown(&format!("the tensor `{}`", shown(name)))) };
        let entry = layers.entry(module).or_default();
        if down {
            entry.0 = Some(shape);
        } else {
            entry.1 = Some(shape);
        }
    }
    if layers.is_empty() {
        return Err(unknown("it holds no LoRA tensors"));
    }
    for (module, pair) in &layers {
        let (Some(a), Some(b)) = pair else { return Err(unknown(&format!("`{}` has only one of its two matrices", shown(module)))) };
        let Some(target) = base.get(&format!("{module}.weight")) else {
            return Err(format!("the base model has no layer `{}`", shown(module)));
        };
        if !fits(a, b, target, config.fan_in_fan_out) {
            return Err(format!("the size of the adapter does not match the base layer `{}`", shown(module)));
        }
    }
    Ok(layers.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lora(module: &str, a: &[u64], b: &[u64]) -> Vec<(String, Vec<u64>)> {
        vec![(format!("base_model.model.{module}.lora_A.weight"), a.to_vec()), (format!("base_model.model.{module}.lora_B.weight"), b.to_vec())]
    }

    fn base() -> BTreeMap<String, Vec<u64>> {
        BTreeMap::from([("model.q.weight".to_owned(), vec![8, 4]), ("conv.weight".to_owned(), vec![8, 4, 3, 3])])
    }

    #[test]
    fn a_matching_adapter_passes_and_a_wrong_size_or_layer_is_refused() {
        let config = LoraConfig::default();
        assert_eq!(check(&lora("model.q", &[2, 4], &[8, 2]), &base(), &config), Ok(1));
        assert_eq!(check(&lora("conv", &[2, 4, 3, 3], &[8, 2, 1, 1]), &base(), &config), Ok(1));
        assert!(check(&lora("model.q", &[2, 5], &[8, 2]), &base(), &config).is_err());
        assert!(check(&lora("model.q", &[2, 4], &[8, 3]), &base(), &config).is_err());
        assert!(check(&lora("model.k", &[2, 4], &[8, 2]), &base(), &config).is_err());
        let turned = LoraConfig { fan_in_fan_out: true, ..LoraConfig::default() };
        assert_eq!(check(&lora("model.q", &[2, 8], &[4, 2]), &base(), &turned), Ok(1));
    }

    #[test]
    fn other_layouts_are_unknown() {
        let config = LoraConfig::default();
        let mut half = lora("model.q", &[2, 4], &[8, 2]);
        half.pop();
        let other = vec![("lora_unet_q.lora_down.weight".to_owned(), vec![2, 4])];
        for bad in [half, other, Vec::new()] {
            assert!(check(&bad, &base(), &config).is_err_and(|e| e.starts_with("unknown adapter format")));
        }
        assert!(parse_config(br#"{"peft_type":"LORA","fan_in_fan_out":true}"#).is_ok_and(|c| c.fan_in_fan_out));
        for bad in [&b"not json"[..], br#"{"peft_type":"IA3"}"#, b"{}"] {
            assert!(parse_config(bad).is_err());
        }
    }
}
