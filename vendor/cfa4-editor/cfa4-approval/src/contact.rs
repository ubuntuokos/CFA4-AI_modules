//! Contact-sheet data for the approval gate (G-2): per scene, the takes with prompt, cost and quality.
//! Costs are whole micro-units of the currency (no floating point), so sums are exact.

use crate::error::ApprovalError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Take {
    pub id: String,
    pub prompt: String,
    /// Cost in micro-units (1/1 000 000) of the currency.
    pub cost_micro: u64,
    /// Quality score 0..=100.
    pub quality: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContactSheet {
    pub scene: String,
    takes: Vec<Take>,
}

pub const MAX_TAKES: usize = 1_000;

impl ContactSheet {
    pub fn new(scene: &str) -> Self {
        Self { scene: scene.to_string(), takes: Vec::new() }
    }

    pub fn add(&mut self, take: Take) -> Result<(), ApprovalError> {
        if take.quality > 100 {
            return Err(ApprovalError::new("APPROVAL_TAKE_QUALITY", "the quality score is 0..=100"));
        }
        if self.takes.len() >= MAX_TAKES {
            return Err(ApprovalError::new("APPROVAL_TAKE_FULL", "the sheet holds the most takes it may"));
        }
        if self.takes.iter().any(|t| t.id == take.id) {
            return Err(ApprovalError::new("APPROVAL_TAKE_DUPLICATE", format!("take '{}' already exists", take.id)));
        }
        self.takes.push(take);
        Ok(())
    }

    pub fn takes(&self) -> &[Take] {
        &self.takes
    }

    /// Total cost, saturating.
    pub fn total_cost_micro(&self) -> u64 {
        self.takes.iter().fold(0u64, |a, t| a.saturating_add(t.cost_micro))
    }

    /// The take with the best quality; ties go to the cheaper, then to the earlier one.
    pub fn best(&self) -> Option<&Take> {
        self.takes.iter().fold(None, |best: Option<&Take>, t| match best {
            Some(b) if (b.quality, std::cmp::Reverse(b.cost_micro)) >= (t.quality, std::cmp::Reverse(t.cost_micro)) => Some(b),
            _ => Some(t),
        })
    }
}
