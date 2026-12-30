//! Optional native backend: dynamic `libaudiocpp`, never downloaded.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::sys::{NativeError, NativeSession, probe_library};

pub struct NativeBackend {
    lib: PathBuf,
    session: Option<NativeSession>,
}

impl NativeBackend {
    pub fn open(lib: &Path) -> Result<Self, NativeError> {
        probe_library(lib)?;
        Ok(Self { lib: lib.to_path_buf(), session: None })
    }

    pub fn load(&mut self, model_path: &Path, task: &str) -> Result<(), NativeError> {
        let api = crate::sys::Api::open(&self.lib)?;
        self.session = Some(NativeSession::load(api, model_path, task)?);
        Ok(())
    }

    pub fn unload(&mut self) {
        self.session = None;
    }

    pub fn run_tts(
        &mut self,
        text: &str,
        language: Option<&str>,
        options: &BTreeMap<String, String>,
    ) -> Result<(Vec<f32>, i32, i32, Option<String>), NativeError> {
        let session = self.session.as_mut().ok_or_else(|| NativeError::Runtime("no native session".into()))?;
        session.run_tts(text, language, options)
    }

    pub fn run_audio(&mut self, samples: &[f32], sample_rate: i32, channels: i32) -> Result<(Vec<f32>, i32, i32, Option<String>), NativeError> {
        let session = self.session.as_mut().ok_or_else(|| NativeError::Runtime("no native session".into()))?;
        session.run_audio(samples, sample_rate, channels)
    }
}
