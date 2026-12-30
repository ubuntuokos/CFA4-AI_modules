//! What is known about a model behind an endpoint (§6.3). Unknown stays unknown: `None` is never
//! read as "no" or as zero.

use serde::{Deserialize, Serialize};

/// Where a value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The server or provider says so.
    ProviderClaimed,
    /// CFA4 measured it.
    Cfa4Measured,
}

/// A value with its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sourced<T> {
    pub value: T,
    pub source: Source,
}

impl<T> Sourced<T> {
    pub fn claimed(value: T) -> Self {
        Self { value, source: Source::ProviderClaimed }
    }

    pub fn measured(value: T) -> Self {
        Self { value, source: Source::Cfa4Measured }
    }
}

/// The capabilities of one model on one endpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    pub streaming: Option<Sourced<bool>>,
    pub tool_calls: Option<Sourced<bool>>,
    pub structured_output: Option<Sourced<bool>>,
    pub reasoning: Option<Sourced<bool>>,
    pub image_input: Option<Sourced<bool>>,
    pub audio_input: Option<Sourced<bool>>,
    pub context_tokens: Option<Sourced<u64>>,
}

fn better<T: Copy>(old: Option<Sourced<T>>, new: Option<Sourced<T>>) -> Option<Sourced<T>> {
    match (old, new) {
        (Some(o), Some(n)) if o.source == Source::Cfa4Measured && n.source == Source::ProviderClaimed => Some(o),
        (o, n) => n.or(o),
    }
}

impl Capabilities {
    /// Takes over what `newer` knows. A claim never replaces a measurement, and an unknown value
    /// never removes a known one.
    pub fn update(&mut self, newer: &Capabilities) {
        self.streaming = better(self.streaming, newer.streaming);
        self.tool_calls = better(self.tool_calls, newer.tool_calls);
        self.structured_output = better(self.structured_output, newer.structured_output);
        self.reasoning = better(self.reasoning, newer.reasoning);
        self.image_input = better(self.image_input, newer.image_input);
        self.audio_input = better(self.audio_input, newer.audio_input);
        self.context_tokens = better(self.context_tokens, newer.context_tokens);
    }
}
