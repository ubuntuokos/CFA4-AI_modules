//! Checks of a chat template, which a runtime renders: the same rules for a GGUF header and for the
//! files beside the weights.

use crate::gguf::{MAX_CHAT_TEMPLATE_BYTES, Verdict};

/// Template text that reaches into the interpreter (server-side template injection).
const ESCAPE_MARKERS: [&str; 6] = ["__subclasses__", "__globals__", "__builtins__", "__import__", "__mro__", "__base__"];

/// The findings of one template: verdict, identifier without the source prefix, description.
pub(crate) fn check(template: &[u8]) -> Vec<(Verdict, &'static str, &'static str)> {
    let mut found = Vec::new();
    if template.len() as u64 > MAX_CHAT_TEMPLATE_BYTES {
        found.push((Verdict::Suspicious, "template-too-long", "the chat template is longer than the inspection bound"));
    }
    match std::str::from_utf8(template) {
        Err(_) => found.push((Verdict::Suspicious, "template-not-utf8", "the chat template is not valid UTF-8")),
        Ok(text) if ESCAPE_MARKERS.iter().any(|m| text.contains(m)) => {
            found.push((Verdict::Malicious, "template-escape", "the chat template reaches into the template interpreter"));
        }
        Ok(text) if text.contains("__") => {
            found.push((Verdict::Suspicious, "template-dunder", "the chat template uses internal (double underscore) names"));
        }
        Ok(_) => {}
    }
    found
}
