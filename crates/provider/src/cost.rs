//! Cost (§6.5): an **estimate** from the price the user typed in. Unknown stays unknown.

use serde::{Deserialize, Serialize};

const MTOK: u128 = 1_000_000;

/// Price per million tokens, in millionths of the user's currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    pub input_per_mtok: u64,
    pub output_per_mtok: u64,
}

impl Price {
    /// The estimate in millionths, rounded up; `None` when a token count is unknown.
    #[must_use]
    pub fn estimate(&self, input_tokens: Option<u64>, output_tokens: Option<u64>) -> Option<u64> {
        let part = |tokens: u64, price: u64| u128::from(tokens).saturating_mul(u128::from(price));
        let sum = part(input_tokens?, self.input_per_mtok).saturating_add(part(output_tokens?, self.output_per_mtok));
        Some(u64::try_from(sum.div_ceil(MTOK)).unwrap_or(u64::MAX))
    }
}
