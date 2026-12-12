//! Model admission gate (plan F4, AC-06/07 groundwork): a model is usable for inference only
//! after `load_model` found it `Ready`/`Resident` in the registry (files and hash re-checked there,
//! licence accepted, resources assessed). The Magnitude service itself loads weights lazily on the
//! first request, so "admitted" is CFA4's policy decision, not a claim that weights are in memory:
//! the warm-up against a real GGUF is Blocked until one is available.

use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicUsize, Ordering},
};

use cfa4_ai_runtime_api::*;

pub(crate) struct Gate {
    registry: Arc<dyn ModelRegistry>,
    admitted: Mutex<Vec<ModelId>>,
    max_resident: AtomicUsize,
}

impl Gate {
    pub(crate) fn new(registry: Arc<dyn ModelRegistry>) -> Self {
        Self { registry, admitted: Mutex::new(Vec::new()), max_resident: AtomicUsize::new(1) }
    }

    pub(crate) fn set_max_resident(&self, n: usize) {
        self.max_resident.store(n.max(1), Ordering::Relaxed);
    }

    pub(crate) fn require_admitted(&self, id: &ModelId) -> Result<(), RuntimeError> {
        if self.admitted.lock().unwrap_or_else(PoisonError::into_inner).contains(id) {
            Ok(())
        } else {
            Err(RuntimeError::InvalidRequest(format!("model {id} is not loaded (call load_model first)")))
        }
    }

    pub(crate) async fn admit(&self, id: &ModelId, device: Option<&DeviceId>) -> Result<ModelStatus, RuntimeError> {
        let mut status = self.registry.inspect(id).await?;
        match &status.state {
            ModelState::Ready | ModelState::Resident => {}
            ModelState::MissingFiles => return Err(RuntimeError::ModelIntegrity(format!("{id}: files missing"))),
            ModelState::HashMismatch => return Err(RuntimeError::ModelIntegrity(format!("{id}: hash mismatch"))),
            ModelState::LicensePending => return Err(RuntimeError::LicenseRequired(id.clone())),
            ModelState::Incompatible { reason } => return Err(RuntimeError::ModelIncompatible(reason.clone())),
            ModelState::ResourceInsufficient { reason } => return Err(RuntimeError::ResourceRejected(reason.clone())),
            other => return Err(RuntimeError::InvalidRequest(format!("model {id} is not ready ({other:?})"))),
        }
        if let Some(d) = device {
            self.registry.assess(id, Some(d.clone())).await?;
        }
        let mut g = self.admitted.lock().unwrap_or_else(PoisonError::into_inner);
        if !g.contains(id) {
            if g.len() >= self.max_resident.load(Ordering::Relaxed) {
                return Err(RuntimeError::ResourceRejected(format!("at most {} model(s) may be loaded at once", self.max_resident.load(Ordering::Relaxed))));
            }
            g.push(id.clone());
        }
        status.state = ModelState::Resident;
        Ok(status)
    }

    pub(crate) fn release(&self, id: &ModelId) -> Result<(), RuntimeError> {
        let mut g = self.admitted.lock().unwrap_or_else(PoisonError::into_inner);
        let before = g.len();
        g.retain(|m| m != id);
        if g.len() == before {
            return Err(RuntimeError::InvalidRequest(format!("model {id} is not loaded")));
        }
        Ok(())
    }

    pub(crate) fn clear(&self) {
        self.admitted.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    struct Stub(ModelState);

    fn manifest(id: &str) -> ModelManifest {
        ModelManifest {
            id: id.into(),
            display_name: id.into(),
            local_path: "/nonexistent/m.gguf".into(),
            format: "gguf".into(),
            file_size_bytes: 1,
            sha256: None,
            source_uri: None,
            model_license: None,
            accepted_license: true,
            user_installed: true,
            runtime_compatibility: vec![],
            task_capabilities: vec![],
        }
    }

    #[async_trait]
    impl ModelRegistry for Stub {
        async fn register_local(&self, m: ModelManifest) -> Result<ModelId, RuntimeError> {
            Ok(m.id)
        }
        async fn inspect(&self, id: &ModelId) -> Result<ModelStatus, RuntimeError> {
            Ok(ModelStatus { manifest: manifest(id), state: self.0.clone(), estimate: None, resident_devices: vec![], last_error: None })
        }
        async fn assess(&self, _: &ModelId, _: Option<DeviceId>) -> Result<ResourceEstimate, RuntimeError> {
            Err(RuntimeError::DeviceUnavailable("stub".into()))
        }
        async fn list(&self) -> Result<Vec<ModelStatus>, RuntimeError> {
            Ok(vec![])
        }
        async fn unregister(&self, _: &ModelId) -> Result<(), RuntimeError> {
            Ok(())
        }
    }

    fn gate(state: ModelState) -> Gate {
        Gate::new(Arc::new(Stub(state)))
    }

    #[tokio::test]
    async fn ready_model_is_admitted_once_and_released() {
        let g = gate(ModelState::Ready);
        assert!(g.require_admitted(&ModelId::from("a")).is_err());
        let st = g.admit(&ModelId::from("a"), None).await.unwrap();
        assert_eq!(st.state, ModelState::Resident);
        g.admit(&ModelId::from("a"), None).await.unwrap();
        g.require_admitted(&ModelId::from("a")).unwrap();
        g.release(&ModelId::from("a")).unwrap();
        assert!(g.require_admitted(&ModelId::from("a")).is_err());
        assert!(g.release(&ModelId::from("a")).is_err());
    }

    #[tokio::test]
    async fn every_unfit_state_is_refused_with_its_own_error() {
        let id: ModelId = "a".into();
        assert!(matches!(gate(ModelState::LicensePending).admit(&id, None).await, Err(RuntimeError::LicenseRequired(_))));
        assert!(matches!(gate(ModelState::MissingFiles).admit(&id, None).await, Err(RuntimeError::ModelIntegrity(_))));
        assert!(matches!(gate(ModelState::HashMismatch).admit(&id, None).await, Err(RuntimeError::ModelIntegrity(_))));
        assert!(matches!(gate(ModelState::Incompatible { reason: "x".into() }).admit(&id, None).await, Err(RuntimeError::ModelIncompatible(_))));
        assert!(matches!(gate(ModelState::ResourceInsufficient { reason: "x".into() }).admit(&id, None).await, Err(RuntimeError::ResourceRejected(_))));
        assert!(matches!(gate(ModelState::Registered).admit(&id, None).await, Err(RuntimeError::InvalidRequest(_))));
        assert!(gate(ModelState::Registered).require_admitted(&id).is_err());
    }

    #[tokio::test]
    async fn resident_cap_and_device_assessment_are_enforced() {
        let g = gate(ModelState::Ready);
        g.admit(&ModelId::from("a"), None).await.unwrap();
        assert!(matches!(g.admit(&ModelId::from("b"), None).await, Err(RuntimeError::ResourceRejected(_))));
        g.set_max_resident(2);
        g.admit(&ModelId::from("b"), None).await.unwrap();
        // A named device is assessed; the stub rejects it, so the model is not admitted.
        assert!(matches!(g.admit(&ModelId::from("c"), Some(&DeviceId::from("gpu0"))).await, Err(RuntimeError::DeviceUnavailable(_))));
        assert!(g.require_admitted(&ModelId::from("c")).is_err());
        g.clear();
        assert!(g.require_admitted(&ModelId::from("a")).is_err());
    }
}
