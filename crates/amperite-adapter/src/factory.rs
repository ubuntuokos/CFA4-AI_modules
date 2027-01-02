//! The provider factory and its `sm_86` gate (CFA4-AMPERITE-INTEGRATION-001 SZ4d, D16, D17).
//!
//! Without a usable NVIDIA compute capability 8.6 card there is no factory, so nothing lists the
//! provider. The decision looks at the capability only, never at a card name.

use std::sync::Arc;

use async_trait::async_trait;
use cfa4_ai_runtime_api::*;

use crate::{AmperiteConfig, AmperiteRuntime, PROVIDER_ID};

/// The pinned source the user builds from (`packaging/amperite-version.env`).
const PIN: &str = include_str!("../../../packaging/amperite-version.env");

/// A value of the pin file, empty when the key is absent.
#[must_use]
pub fn pin(key: &str) -> &'static str {
    PIN.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| *k == key).map_or("", |(_, v)| v.trim())
}

/// The cards Amperite can run on: available NVIDIA `sm_86` GPUs with a UUID that the user has not
/// excluded.
#[must_use]
pub fn eligible(devices: &[DeviceProfile]) -> Vec<&DeviceProfile> {
    devices
        .iter()
        .filter(|d| d.kind == DeviceKind::Gpu && d.vendor == Vendor::Nvidia && d.is_available && d.role != GpuRole::Excluded)
        .filter(|d| d.compute.architecture == GpuArchitecture::NvidiaSm { major: 8, minor: 6 })
        .filter(|d| d.uuid.as_deref().is_some_and(|u| !u.is_empty()))
        .collect()
}

pub struct AmperiteFactory {
    config: AmperiteConfig,
    registry: Arc<dyn ModelRegistry>,
}

impl AmperiteFactory {
    /// `None` when no card passes the gate. One card is used, a display card only if there is no
    /// other; `config.gpu_ids` is replaced by it.
    #[must_use]
    pub fn new(mut config: AmperiteConfig, registry: Arc<dyn ModelRegistry>, devices: &[DeviceProfile]) -> Option<Self> {
        let mut cards = eligible(devices);
        cards.sort_by_key(|d| d.role == GpuRole::Display);
        config.gpu_ids = vec![cards.first()?.uuid.clone()?];
        Some(Self { config, registry })
    }

    fn runtime(&self) -> AmperiteRuntime {
        AmperiteRuntime::new(self.config.clone(), pin("CFA4_AMPERITE_GIT_COMMIT").into(), self.registry.clone())
    }
}

#[async_trait]
impl RuntimeProviderFactory for AmperiteFactory {
    fn provider_id(&self) -> &'static str {
        PROVIDER_ID
    }

    fn supported_tasks(&self) -> Vec<InferenceTask> {
        vec![InferenceTask::TextGeneration, InferenceTask::ChatCompletion]
    }

    /// The version is checked when a model is loaded; here only the presence of the local build.
    async fn probe(&self) -> Result<ProviderProbe, RuntimeError> {
        let built = self.config.executable.is_file();
        Ok(ProviderProbe {
            available: built,
            version: None,
            backends: vec![BackendKind::Cuda],
            devices: self.runtime().enumerate_devices().await?,
            incompatibilities: if built { Vec::new() } else { vec!["MISSING_DEPENDENCY: the locally built `basalt` executable was not found".into()] },
        })
    }

    async fn create(&self, config: RuntimeConfig) -> Result<Box<dyn InferenceRuntime>, RuntimeError> {
        if !self.config.executable.is_file() {
            return Err(RuntimeError::StartupFailed("MISSING_DEPENDENCY: the locally built `basalt` executable was not found".into()));
        }
        let runtime = self.runtime();
        runtime.start(config).await?;
        Ok(Box::new(runtime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(uuid: &str, minor: u8, role: GpuRole) -> DeviceProfile {
        let mut d = DeviceProfile::empty(uuid.into(), DeviceKind::Gpu, Vendor::Nvidia, "card".into());
        d.uuid = Some(uuid.into());
        d.compute.architecture = GpuArchitecture::NvidiaSm { major: 8, minor };
        d.role = role;
        d.is_available = true;
        d
    }

    struct NoModels;

    #[async_trait]
    impl ModelRegistry for NoModels {
        async fn register_local(&self, _: ModelManifest) -> Result<ModelId, RuntimeError> {
            Err(RuntimeError::RuntimeUnavailable)
        }
        async fn inspect(&self, _: &ModelId) -> Result<ModelStatus, RuntimeError> {
            Err(RuntimeError::RuntimeUnavailable)
        }
        async fn assess(&self, _: &ModelId, _: Option<DeviceId>) -> Result<ResourceEstimate, RuntimeError> {
            Err(RuntimeError::RuntimeUnavailable)
        }
        async fn list(&self) -> Result<Vec<ModelStatus>, RuntimeError> {
            Ok(Vec::new())
        }
        async fn unregister(&self, _: &ModelId) -> Result<(), RuntimeError> {
            Err(RuntimeError::RuntimeUnavailable)
        }
    }

    fn factory(devices: &[DeviceProfile]) -> Option<AmperiteFactory> {
        let config = AmperiteConfig {
            executable: "/nonexistent/basalt".into(),
            allowed_versions: Vec::new(),
            model: Default::default(),
            data_dir: "/nonexistent".into(),
            gpu_ids: Vec::new(),
            startup_timeout: std::time::Duration::from_secs(1),
            shutdown_timeout: std::time::Duration::from_secs(1),
        };
        AmperiteFactory::new(config, Arc::new(NoModels), devices)
    }

    #[test]
    fn without_a_usable_sm_86_card_there_is_no_provider() {
        assert!(factory(&[]).is_none());
        assert!(factory(&[card("GPU-a", 0, GpuRole::Compute), card("GPU-b", 6, GpuRole::Excluded)]).is_none());
    }

    #[test]
    fn a_compute_card_is_preferred_to_the_display_card() {
        let cards = [card("GPU-shows", 6, GpuRole::Display), card("GPU-works", 6, GpuRole::Auto)];
        assert_eq!(factory(&cards).map(|f| f.config.gpu_ids), Some(vec!["GPU-works".to_owned()]));
        assert_eq!(factory(&cards[..1]).map(|f| f.config.gpu_ids), Some(vec!["GPU-shows".to_owned()]));
    }

    #[test]
    fn the_pin_names_a_commit() {
        assert_eq!(pin("CFA4_AMPERITE_GIT_COMMIT").len(), 40);
    }
}
