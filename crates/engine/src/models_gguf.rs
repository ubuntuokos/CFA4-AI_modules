//! Compatibility report of a local GGUF file (CFA4-AGENTIC-INTELLIGENCE-001 7.1 and 7.2, E4):
//! the security inspection of `cfa4-ai-models` feeds the llmfit verdict. Estimates only, so the
//! state is always `UNVERIFIED`; a file that may not be loaded gets no fit verdict.

use std::path::Path;

use cfa4_ai_llmfit::{Engine, Fit, GgufFacts, Hardware, Measured, Mode, Verdict};
use cfa4_ai_models::{GgufReport, Verdict as Security, gguf};
use serde_json::{Value, json};

fn facts(r: &GgufReport, file_bytes: u64) -> GgufFacts {
    let n = |v: Option<u64>| v.and_then(|v| u32::try_from(v).ok());
    GgufFacts {
        architecture: r.architecture.clone().unwrap_or_default(),
        parameters: r.parameter_count,
        context_length: n(r.context_length),
        layers: n(r.block_count),
        embedding_length: n(r.embedding_length),
        heads: n(r.head_count),
        kv_heads: n(r.head_count_kv),
        file_bytes,
    }
}

/// The fit verdict and the `gguf` part of the `models.fit` reply.
pub(crate) fn report(path: &Path, measured: Measured, hw: &Hardware) -> (Verdict, Value) {
    let (inspection, file_bytes) = match (gguf::inspect(path), std::fs::metadata(path)) {
        (Ok(r), Ok(m)) => (r, m.len()),
        (Err(e), _) => return unreadable(&e.to_string()),
        (_, Err(e)) => return unreadable(&e.to_string()),
    };
    let load = match inspection.verdict {
        Security::Clean => "allowed",
        Security::Suspicious => "needsApproval",
        Security::Incomplete | Security::Error | Security::Malicious => "refused",
    };
    let shards = inspection.split.map_or(1, |(_, count)| count);
    let mut warnings = Vec::new();
    if load == "refused" {
        warnings.push("the security inspection does not allow this file to be loaded");
    } else if load == "needsApproval" {
        warnings.push("unusual content: the file needs approval before it is loaded");
    }
    if shards > 1 {
        warnings.push("one shard of a split model: its size says nothing about the whole");
    }
    let verdict = if load == "refused" || shards > 1 {
        Verdict::Unknown
    } else {
        let quant = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.rsplit('-').next()).unwrap_or("gguf");
        Engine::new().verdict_gguf(&facts(&inspection, file_bytes), quant, measured, hw)
    };
    match &verdict {
        Verdict::Fit { fit: Fit::TooTight, .. } => warnings.push("not enough memory on this computer"),
        Verdict::Fit { fit: Fit::Marginal, .. } => warnings.push("fits only marginally"),
        Verdict::Unknown => warnings.push("the memory need is unknown: do not start the model"),
        _ => {}
    }
    if matches!(verdict, Verdict::Fit { mode: Mode::CpuOnly | Mode::CpuOffload, .. }) {
        warnings.push("runs on the processor in whole or in part: expect slow output");
    }
    let report = json!({
        "state": "UNVERIFIED",
        "load": load,
        "security": {"verdict": inspection.verdict, "findings": inspection.findings},
        "architecture": inspection.architecture,
        "contextLength": inspection.context_length,
        "parameterCount": inspection.parameter_count,
        "tensorTypes": inspection.tensor_types,
        "warnings": warnings,
    });
    (verdict, report)
}

fn unreadable(error: &str) -> (Verdict, Value) {
    let report = json!({"state": "UNVERIFIED", "load": "refused", "warnings": [format!("the file cannot be read: {error}")]});
    (Verdict::Unknown, report)
}
