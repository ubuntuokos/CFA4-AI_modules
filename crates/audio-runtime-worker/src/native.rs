//! Optional native backend: dynamic `libaudiocpp`, never downloaded.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use crate::sys::{Api, NativeError, NativeInput, NativeModel, NativeResult};

pub struct NativeBackend {
    api: Arc<Api>,
    models: HashMap<String, NativeModel>,
}

impl NativeBackend {
    pub fn open(lib: &Path) -> Result<Self, NativeError> {
        Ok(Self { api: Arc::new(Api::open(lib)?), models: HashMap::new() })
    }

    pub fn load(&mut self, model_id: &str, model_path: &Path) -> Result<(), NativeError> {
        self.models.remove(model_id);
        let model = NativeModel::load(Arc::clone(&self.api), model_path)?;
        self.models.insert(model_id.to_string(), model);
        Ok(())
    }

    pub fn unload(&mut self, model_id: &str) {
        self.models.remove(model_id);
    }

    pub fn run(&mut self, model_id: &str, task: &str, input: &NativeInput<'_>) -> Result<NativeResult, NativeError> {
        let model = self.models.get_mut(model_id).ok_or_else(|| NativeError::Runtime("model is not loaded".into()))?;
        model.run(task, input)
    }
}
