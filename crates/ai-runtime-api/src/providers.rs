//! The one listing of AI runtime providers behind [`RuntimeProviderFactory`]
//! (CFA4-MODEL-RUNTIME-MANAGER-001 MR-01, NAI-1 Backend Registry, decision N1).
//!
//! Two sources meet here, and neither blocks the other: the factories this process registered,
//! and the rows of `ai.runtime_provider`. A factory without a row (or without a database) is
//! listed as `discovered`. A row without a factory is listed as it is stored. A provider is
//! selectable automatically only when it is registered, stored, enabled and has a `validated`
//! or `experimental` status (MRM 1.2 AC-02).

use serde::{Deserialize, Serialize};

use crate::{RuntimeError, RuntimeProviderFactory};

/// The status of a runtime provider (the `ai.runtime_provider.status` check).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderStatus {
    Discovered,
    ValidationPending,
    Validated,
    Experimental,
    Hold,
    Disabled,
}

impl ProviderStatus {
    /// Every status, in the order of the table check.
    pub const ALL: [ProviderStatus; 6] = [
        ProviderStatus::Discovered,
        ProviderStatus::ValidationPending,
        ProviderStatus::Validated,
        ProviderStatus::Experimental,
        ProviderStatus::Hold,
        ProviderStatus::Disabled,
    ];

    /// The snake_case name the database stores.
    pub fn as_str(self) -> &'static str {
        match self {
            ProviderStatus::Discovered => "discovered",
            ProviderStatus::ValidationPending => "validation_pending",
            ProviderStatus::Validated => "validated",
            ProviderStatus::Experimental => "experimental",
            ProviderStatus::Hold => "hold",
            ProviderStatus::Disabled => "disabled",
        }
    }

    /// The status with this stored name; `None` for an unknown name.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == name)
    }

    /// True only for `validated` and `experimental`: the other states never auto-select.
    pub fn auto_selectable(self) -> bool {
        matches!(self, ProviderStatus::Validated | ProviderStatus::Experimental)
    }
}

/// The part of an `ai.runtime_provider` row the listing needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRecord {
    pub provider_id: String,
    pub display_name: String,
    pub status: ProviderStatus,
    pub enabled: bool,
    pub tasks: Vec<String>,
}

/// One line of the provider listing: what is known about a provider in this process and in the
/// database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderListing {
    pub provider_id: String,
    pub display_name: String,
    /// A factory of this process is registered under this id.
    pub registered: bool,
    /// An `ai.runtime_provider` row exists.
    pub in_registry: bool,
    pub status: ProviderStatus,
    pub enabled: bool,
    /// Capability ids (`InferenceTask::capability_id`): from the factory when registered,
    /// otherwise from the stored row.
    pub tasks: Vec<String>,
    /// The provider may be chosen automatically.
    pub selectable: bool,
}

/// The registered provider factories, and the one listing built from them and the stored rows.
#[derive(Default)]
pub struct ProviderRegistry {
    factories: Vec<Box<dyn RuntimeProviderFactory>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a factory. The provider id is the identity: an empty id or a second factory with the
    /// same id is refused.
    pub fn register(&mut self, factory: Box<dyn RuntimeProviderFactory>) -> Result<(), RuntimeError> {
        let id = factory.provider_id();
        if id.is_empty() {
            return Err(RuntimeError::InvalidRequest("a provider needs an id".into()));
        }
        if self.factories.iter().any(|f| f.provider_id() == id) {
            return Err(RuntimeError::InvalidRequest(format!("provider `{id}` is already registered")));
        }
        self.factories.push(factory);
        Ok(())
    }

    /// The factory registered under this id.
    pub fn factory(&self, provider_id: &str) -> Option<&dyn RuntimeProviderFactory> {
        self.factories.iter().find(|f| f.provider_id() == provider_id).map(|f| f.as_ref())
    }

    /// The ids of the registered factories, in registration order.
    pub fn factory_ids(&self) -> Vec<&'static str> {
        self.factories.iter().map(|f| f.provider_id()).collect()
    }

    /// One listing of every provider: each registered factory and each stored row, by provider
    /// id. A factory without a row is listed as `discovered` and is not selectable; a row without
    /// a factory is listed and is not selectable. `records` may be empty (no database).
    pub fn listing(&self, records: &[ProviderRecord]) -> Vec<ProviderListing> {
        let mut out: Vec<ProviderListing> = Vec::with_capacity(self.factories.len() + records.len());
        for f in &self.factories {
            let id = f.provider_id();
            let record = records.iter().find(|r| r.provider_id == id);
            let status = record.map(|r| r.status).unwrap_or(ProviderStatus::Discovered);
            let enabled = record.is_some_and(|r| r.enabled);
            out.push(ProviderListing {
                provider_id: id.to_owned(),
                display_name: record.map(|r| r.display_name.clone()).unwrap_or_else(|| id.to_owned()),
                registered: true,
                in_registry: record.is_some(),
                status,
                enabled,
                tasks: f.supported_tasks().iter().map(|t| t.capability_id().to_owned()).collect(),
                selectable: record.is_some() && enabled && status.auto_selectable(),
            });
        }
        for r in records {
            if self.factories.iter().any(|f| f.provider_id() == r.provider_id) {
                continue;
            }
            out.push(ProviderListing {
                provider_id: r.provider_id.clone(),
                display_name: r.display_name.clone(),
                registered: false,
                in_registry: true,
                status: r.status,
                enabled: r.enabled,
                tasks: r.tasks.clone(),
                selectable: false,
            });
        }
        out.sort_by(|a, b| a.provider_id.cmp(&b.provider_id));
        out
    }

    /// The ids a caller may pick automatically: registered, enabled, and `validated` or
    /// `experimental`, by provider id.
    pub fn selectable(&self, records: &[ProviderRecord]) -> Vec<String> {
        self.listing(records).into_iter().filter(|p| p.selectable).map(|p| p.provider_id).collect()
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;

    use super::*;
    use crate::mock::MockFactory;
    use crate::{InferenceRuntime, InferenceTask, ProviderProbe, RuntimeConfig};

    /// A second factory, so the listing has more than one provider.
    struct QuietFactory;

    #[async_trait]
    impl RuntimeProviderFactory for QuietFactory {
        fn provider_id(&self) -> &'static str {
            "quiet"
        }
        fn supported_tasks(&self) -> Vec<InferenceTask> {
            vec![InferenceTask::Embedding]
        }
        async fn probe(&self) -> Result<ProviderProbe, RuntimeError> {
            Err(RuntimeError::StartupFailed("not installed".into()))
        }
        async fn create(&self, _config: RuntimeConfig) -> Result<Box<dyn InferenceRuntime>, RuntimeError> {
            Err(RuntimeError::StartupFailed("not installed".into()))
        }
    }

    fn record(id: &str, status: ProviderStatus, enabled: bool) -> ProviderRecord {
        ProviderRecord { provider_id: id.into(), display_name: format!("{id} display"), status, enabled, tasks: vec!["stored_task".into()] }
    }

    #[test]
    fn a_factory_is_listed_without_a_database_and_is_not_selectable_until_validated() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(MockFactory)).expect("register");
        assert_eq!(registry.factory_ids(), vec!["mock"]);
        assert!(registry.register(Box::new(MockFactory)).is_err(), "the same id twice is refused");
        assert!(registry.factory("mock").is_some());
        assert!(registry.factory("other").is_none());

        // no database: the factory list is not blocked
        let listed = registry.listing(&[]);
        assert_eq!(listed.len(), 1);
        assert!(listed[0].registered && !listed[0].in_registry && !listed[0].enabled && !listed[0].selectable);
        assert_eq!(listed[0].status, ProviderStatus::Discovered);
        assert_eq!(listed[0].display_name, "mock");
        assert_eq!(listed[0].tasks, vec!["text_generation"]);
        assert!(registry.selectable(&[]).is_empty());
    }

    #[test]
    fn only_registered_enabled_validated_or_experimental_providers_are_selectable() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(MockFactory)).expect("register");
        registry.register(Box::new(QuietFactory)).expect("register");

        for status in ProviderStatus::ALL {
            let records = [record("mock", status, true)];
            let selectable = registry.selectable(&records);
            if status.auto_selectable() {
                assert_eq!(selectable, vec!["mock".to_owned()], "{status:?}");
            } else {
                assert!(selectable.is_empty(), "{status:?}");
            }
        }
        assert!(registry.selectable(&[record("mock", ProviderStatus::Validated, false)]).is_empty(), "disabled is never selectable");

        // a row without a factory and a factory without a row both appear in the one listing
        let records = [record("mock", ProviderStatus::Validated, true), record("ghost", ProviderStatus::Validated, true)];
        let listed = registry.listing(&records);
        let ids: Vec<&str> = listed.iter().map(|p| p.provider_id.as_str()).collect();
        assert_eq!(ids, vec!["ghost", "mock", "quiet"]);
        let mock = listed.iter().find(|p| p.provider_id == "mock").expect("mock listed");
        assert!(mock.registered && mock.in_registry && mock.selectable);
        assert_eq!(mock.display_name, "mock display", "the stored name wins");
        assert_eq!(mock.tasks, vec!["text_generation"], "the factory states what it runs");
        let ghost = listed.iter().find(|p| p.provider_id == "ghost").expect("ghost listed");
        assert!(!ghost.registered && ghost.in_registry && !ghost.selectable);
        assert_eq!(ghost.tasks, vec!["stored_task"]);
        let quiet = listed.iter().find(|p| p.provider_id == "quiet").expect("quiet listed");
        assert!(quiet.registered && !quiet.in_registry && !quiet.selectable);
        assert_eq!(registry.selectable(&records), vec!["mock".to_owned()]);
    }

    #[test]
    fn status_names_round_trip() {
        for s in ProviderStatus::ALL {
            assert_eq!(ProviderStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(ProviderStatus::parse("still_running"), None);
        assert_eq!(serde_json::to_string(&ProviderStatus::ValidationPending).expect("json"), "\"validation_pending\"");
    }
}
