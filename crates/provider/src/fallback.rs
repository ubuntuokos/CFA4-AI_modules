//! Fallback (§6.5): only to endpoints the user put in order, only when the same data may be sent
//! there, and never when the failed request may already have run.

use serde::{Deserialize, Serialize};

use crate::consent::{ConsentSet, DataOrigin, Outgoing, ProjectId};
use crate::{EndpointSet, MAX_ENDPOINTS};

/// What is known about a request that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    /// It never left: no connection.
    NotSent,
    /// The server answered that it did not run it (no key, quota, busy).
    Refused,
    /// It may have run. Nothing is sent again by itself; the user decides.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub endpoint: String,
    pub model: String,
}

/// The user's order. Off by default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FallbackChain {
    pub enabled: bool,
    pub order: Vec<Candidate>,
}

/// The request that is looking for another endpoint.
#[derive(Debug, Clone, Copy)]
pub struct Retry<'a> {
    pub delivery: Delivery,
    pub project: Option<&'a ProjectId>,
    pub origins: &'a [DataOrigin],
    /// The endpoints already asked.
    pub tried: &'a [String],
}

impl FallbackChain {
    /// The next endpoint that may receive the request, if any.
    #[must_use]
    pub fn next(&self, retry: &Retry<'_>, endpoints: &EndpointSet, consents: &ConsentSet) -> Option<&Candidate> {
        if !self.enabled || retry.delivery == Delivery::Unknown {
            return None;
        }
        self.order.iter().take(MAX_ENDPOINTS).find(|c| {
            if retry.tried.contains(&c.endpoint) {
                return false;
            }
            let Ok(endpoint) = endpoints.get(&c.endpoint) else { return false };
            let destination = endpoint.address.to_string();
            let out = Outgoing {
                class: endpoint.class(&c.model, false),
                project: retry.project,
                endpoint: &endpoint.id,
                destination: &destination,
                origins: retry.origins,
            };
            out.admit(consents).is_ok()
        })
    }
}
