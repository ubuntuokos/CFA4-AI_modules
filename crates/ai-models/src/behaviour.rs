//! What is claimed about a model's refusal behaviour (CFA4-LOCALLY-UNCENSORED-ADAPTATION-001 4.1).
//! It is a claim of the publisher or of the user: CFA4 never measures it and never infers it
//! from a name. It grants and takes away no right; it only keeps a restricted model from being
//! picked without the user's own choice.

use serde::{Deserialize, Serialize};

use crate::record::ModelId;

/// The claimed behaviour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behaviour {
    /// Nothing is known.
    #[default]
    Unknown,
    /// Shipped with the publisher's own safety tuning.
    Standard,
    /// The publisher describes it as less restrictive.
    LowRestriction,
    /// The refusal behaviour was changed after training (abliteration and the like).
    RefusalModified,
}

impl Behaviour {
    /// The stable name used in records, the database and command answers.
    pub fn name(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Standard => "standard",
            Self::LowRestriction => "low_restriction",
            Self::RefusalModified => "refusal_modified",
        }
    }

    /// The value of a stable name.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Unknown, Self::Standard, Self::LowRestriction, Self::RefusalModified].into_iter().find(|b| b.name() == name)
    }

    /// Whether such a model is used only when the user chose it.
    pub fn needs_choice(self) -> bool {
        matches!(self, Self::LowRestriction | Self::RefusalModified)
    }
}

/// Who says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimSource {
    Publisher,
    User,
}

impl ClaimSource {
    /// The stable name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Publisher => "publisher",
            Self::User => "user",
        }
    }

    /// The value of a stable name.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Publisher, Self::User].into_iter().find(|c| c.name() == name)
    }
}

/// The label of one model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BehaviourLabel {
    pub behaviour: Behaviour,
    pub source: ClaimSource,
    /// The model it was derived from, when the publisher says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_model: Option<ModelId>,
}
