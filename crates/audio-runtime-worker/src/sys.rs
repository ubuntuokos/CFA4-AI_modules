//! The only module of this crate with `unsafe`: load `libaudiocpp` at run time and call it.
//! Safe wrappers return `Result`. No panic crosses the FFI boundary.

#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::path::Path;
use std::ptr;

use libloading::Library;

use crate::ffi::*;

#[derive(Debug, thiserror::Error)]
pub enum NativeError {
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    Abi(String),
    #[error("{0}")]
    Runtime(String),
}

/// Copies one function pointer out of `lib`.
///
/// # Safety
/// `T` must be the exact C signature of the symbol `name` in `lib`.
unsafe fn symbol<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, NativeError> {
    // SAFETY: the caller guarantees `T` matches the symbol's C signature; the pointer is used
    // only while `lib` stays loaded (kept next to the pointers in `Api`).
    let s = unsafe { lib.get::<T>(name) }.map_err(|e| NativeError::Unavailable(format!("symbol {} missing: {e}", String::from_utf8_lossy(name))))?;
    Ok(*s)
}

/// Loaded C API. Dropping it unloads the library after handles are freed by the session.
pub struct Api {
    _lib: Library,
    abi_version: FnAbiVersion,
    last_error: FnLastError,
    registry_create: FnRegistryCreate,
    registry_free: FnRegistryFree,
    model_load: FnModelLoad,
    model_free: FnModelFree,
    session_create: FnSessionCreate,
    session_free: FnSessionFree,
    session_run: FnSessionRun,
    request_create: FnRequestCreate,
    request_free: FnRequestFree,
    request_set_text: FnRequestSetText,
    request_set_audio: FnRequestSetAudio,
    request_set_option: FnRequestSetOption,
    result_free: FnResultFree,
    result_audio: FnResultAudio,
    result_text: FnResultText,
}

impl Api {
    /// Opens an explicit library path. Never searches the system and never downloads.
    pub fn open(path: &Path) -> Result<Self, NativeError> {
        if !path.is_absolute() {
            return Err(NativeError::Unavailable("library path must be absolute".into()));
        }
        // SAFETY: `Library::new` loads the user-supplied shared object; we immediately check
        // the ABI version before calling any other entry point.
        let lib = unsafe { Library::new(path) }.map_err(|e| NativeError::Unavailable(format!("{}: {e}", path.display())))?;
        // SAFETY: `audiocpp_abi_version` takes no arguments and returns a packed u32.
        let abi_version: FnAbiVersion = unsafe { symbol(&lib, b"audiocpp_abi_version\0")? };
        // SAFETY: resolved from the loaded library; no arguments.
        let packed = unsafe { abi_version() };
        if !abi_accepted(packed) {
            return Err(NativeError::Abi(format!("libaudiocpp ABI {packed:#x} is not accepted (need major 0, minor >= 7)")));
        }
        // SAFETY: each `symbol` call is paired with the matching C signature from `ffi`.
        let api = unsafe {
            Self {
                abi_version,
                last_error: symbol(&lib, b"audiocpp_last_error\0")?,
                registry_create: symbol(&lib, b"audiocpp_registry_create\0")?,
                registry_free: symbol(&lib, b"audiocpp_registry_free\0")?,
                model_load: symbol(&lib, b"audiocpp_model_load\0")?,
                model_free: symbol(&lib, b"audiocpp_model_free\0")?,
                session_create: symbol(&lib, b"audiocpp_session_create\0")?,
                session_free: symbol(&lib, b"audiocpp_session_free\0")?,
                session_run: symbol(&lib, b"audiocpp_session_run\0")?,
                request_create: symbol(&lib, b"audiocpp_request_create\0")?,
                request_free: symbol(&lib, b"audiocpp_request_free\0")?,
                request_set_text: symbol(&lib, b"audiocpp_request_set_text\0")?,
                request_set_audio: symbol(&lib, b"audiocpp_request_set_audio\0")?,
                request_set_option: symbol(&lib, b"audiocpp_request_set_option\0")?,
                result_free: symbol(&lib, b"audiocpp_result_free\0")?,
                result_audio: symbol(&lib, b"audiocpp_result_audio\0")?,
                result_text: symbol(&lib, b"audiocpp_result_text\0")?,
                _lib: lib,
            }
        };
        Ok(api)
    }

    pub fn abi_packed(&self) -> u32 {
        // SAFETY: `abi_version` was resolved from the loaded library and takes no arguments.
        unsafe { (self.abi_version)() }
    }

    fn last_error_string(&self) -> String {
        // SAFETY: `last_error` returns a borrowed C string valid until the next call on this thread.
        unsafe {
            let p = (self.last_error)();
            if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
        }
    }

    fn check(&self, status: i32) -> Result<(), NativeError> {
        if status == AUDIOCPP_OK { Ok(()) } else { Err(NativeError::Runtime(self.last_error_string())) }
    }
}

/// Persistent native session: registry + model + session stay alive until unload.
pub struct NativeSession {
    api: Api,
    registry: *mut audiocpp_registry,
    model: *mut audiocpp_model,
    session: *mut audiocpp_session,
}

// SAFETY: the C API forbids concurrent use of one handle; this worker owns the session on one
// thread and never shares it. `Send` only moves the unique owner to that worker thread.
unsafe impl Send for NativeSession {}

impl NativeSession {
    pub fn load(api: Api, model_path: &Path, task: &str) -> Result<Self, NativeError> {
        let path = CString::new(model_path.to_string_lossy().as_bytes()).map_err(|e| NativeError::Runtime(e.to_string()))?;
        let task_c = CString::new(task).map_err(|e| NativeError::Runtime(e.to_string()))?;
        let mode = CString::new("offline").map_err(|e| NativeError::Runtime(e.to_string()))?;
        let mut registry = ptr::null_mut();
        // SAFETY: out pointer is valid; config_path NULL selects the default loader set.
        api.check(unsafe { (api.registry_create)(ptr::null(), &mut registry) })?;
        if registry.is_null() {
            return Err(NativeError::Runtime("registry_create returned null".into()));
        }
        let mut model = ptr::null_mut();
        // SAFETY: registry is the handle we just created; path is a valid C string; config/options NULL is allowed.
        let load_status = unsafe { (api.model_load)(registry, path.as_ptr(), ptr::null(), ptr::null(), &mut model) };
        if let Err(e) = api.check(load_status) {
            // SAFETY: registry was created above and is freed once.
            unsafe { (api.registry_free)(registry) };
            return Err(e);
        }
        // NULL means one CPU thread. Music generation needs the best device the library has.
        let best = c"best";
        let backend = if task == "gen" {
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(64));
            audiocpp_backend_config { backend: best.as_ptr(), device: 0, threads: threads as i32 }
        } else {
            audiocpp_backend_config { backend: ptr::null(), device: 0, threads: 1 }
        };
        let mut session = ptr::null_mut();
        // SAFETY: model is loaded; task/mode are valid C strings; backend config lives for the call.
        let sess_status = unsafe { (api.session_create)(model, task_c.as_ptr(), mode.as_ptr(), &backend, ptr::null(), &mut session) };
        if let Err(e) = api.check(sess_status) {
            // SAFETY: model and registry are owned by this failed load path.
            unsafe {
                (api.model_free)(model);
                (api.registry_free)(registry);
            }
            return Err(e);
        }
        Ok(Self { api, registry, model, session })
    }

    pub fn run_tts(
        &mut self,
        text: &str,
        language: Option<&str>,
        options: &BTreeMap<String, String>,
    ) -> Result<(Vec<f32>, i32, i32, Option<String>), NativeError> {
        let text_c = CString::new(text).map_err(|e| NativeError::Runtime(e.to_string()))?;
        let lang_c = language.map(CString::new).transpose().map_err(|e| NativeError::Runtime(e.to_string()))?;
        // SAFETY: request_create returns an owned handle or null.
        let req = unsafe { (self.api.request_create)() };
        if req.is_null() {
            return Err(NativeError::Runtime("request_create returned null".into()));
        }
        let lang_ptr = lang_c.as_ref().map(|s| s.as_ptr()).unwrap_or(ptr::null());
        // SAFETY: req is owned; text/lang pointers stay valid for the call.
        let set = unsafe { (self.api.request_set_text)(req, text_c.as_ptr(), lang_ptr) };
        if let Err(e) = self.api.check(set) {
            // SAFETY: `req` is the handle created above and is freed once on this error path.
            unsafe { (self.api.request_free)(req) };
            return Err(e);
        }
        if let Err(e) = self.set_options(req, options) {
            // SAFETY: `req` is the handle created above and is freed once on this error path.
            unsafe { (self.api.request_free)(req) };
            return Err(e);
        }
        let mut result = ptr::null_mut();
        // SAFETY: session and request are live handles owned by this worker.
        let run = unsafe { (self.api.session_run)(self.session, req, &mut result) };
        // SAFETY: `req` is still owned here and is freed once after the run.
        unsafe { (self.api.request_free)(req) };
        self.api.check(run)?;
        if result.is_null() {
            return Err(NativeError::Runtime("session_run returned null result".into()));
        }
        let copied = self.copy_result(result);
        // SAFETY: result is owned by this call.
        unsafe { (self.api.result_free)(result) };
        copied
    }

    fn set_options(&self, req: *mut audiocpp_request, options: &BTreeMap<String, String>) -> Result<(), NativeError> {
        for (key, value) in options {
            let key = CString::new(key.as_str()).map_err(|e| NativeError::Runtime(e.to_string()))?;
            let value = CString::new(value.as_str()).map_err(|e| NativeError::Runtime(e.to_string()))?;
            // SAFETY: `req` is live and owned by the caller; the C API copies both strings.
            self.api.check(unsafe { (self.api.request_set_option)(req, key.as_ptr(), value.as_ptr()) })?;
        }
        Ok(())
    }

    pub fn run_audio(&mut self, samples: &[f32], sample_rate: i32, channels: i32) -> Result<(Vec<f32>, i32, i32, Option<String>), NativeError> {
        if sample_rate <= 0 || channels <= 0 {
            return Err(NativeError::Runtime("sample_rate and channels must be positive".into()));
        }
        let frames = samples.len() / (channels as usize);
        // SAFETY: request_create returns an owned handle or null.
        let req = unsafe { (self.api.request_create)() };
        if req.is_null() {
            return Err(NativeError::Runtime("request_create returned null".into()));
        }
        // SAFETY: samples live for the call; the C API copies them.
        let set = unsafe { (self.api.request_set_audio)(req, samples.as_ptr(), frames, sample_rate, channels) };
        if let Err(e) = self.api.check(set) {
            // SAFETY: `req` is the handle created above and is freed once on this error path.
            unsafe { (self.api.request_free)(req) };
            return Err(e);
        }
        let mut result = ptr::null_mut();
        // SAFETY: session and request are live handles owned by this worker.
        let run = unsafe { (self.api.session_run)(self.session, req, &mut result) };
        // SAFETY: `req` is still owned here and is freed once after the run.
        unsafe { (self.api.request_free)(req) };
        self.api.check(run)?;
        if result.is_null() {
            return Err(NativeError::Runtime("session_run returned null result".into()));
        }
        let copied = self.copy_result(result);
        // SAFETY: result is owned by this call.
        unsafe { (self.api.result_free)(result) };
        copied
    }

    fn copy_result(&self, result: *mut audiocpp_result) -> Result<(Vec<f32>, i32, i32, Option<String>), NativeError> {
        let mut samples_ptr: *const f32 = ptr::null();
        let mut frames: usize = 0;
        let mut rate: i32 = 0;
        let mut channels: i32 = 0;
        // SAFETY: result is live until the caller frees it; out pointers are valid.
        let audio_status = unsafe { (self.api.result_audio)(result, &mut samples_ptr, &mut frames, &mut rate, &mut channels) };
        let mut pcm = Vec::new();
        if audio_status == AUDIOCPP_OK && !samples_ptr.is_null() && channels > 0 {
            let n = frames.checked_mul(channels as usize).ok_or_else(|| NativeError::Runtime("audio size overflow".into()))?;
            if n > (1 << 28) {
                return Err(NativeError::Runtime("audio result too large".into()));
            }
            // SAFETY: the C API guarantees `samples_ptr` is valid for `frames * channels` floats until result is freed.
            let slice = unsafe { std::slice::from_raw_parts(samples_ptr, n) };
            pcm.extend_from_slice(slice);
        }
        let mut text_ptr: *const std::os::raw::c_char = ptr::null();
        let mut lang_ptr: *const std::os::raw::c_char = ptr::null();
        // SAFETY: result is live; out pointers are valid. Missing text returns NOT_AVAILABLE.
        let text_status = unsafe { (self.api.result_text)(result, &mut text_ptr, &mut lang_ptr) };
        let text = if text_status == AUDIOCPP_OK && !text_ptr.is_null() {
            // SAFETY: borrowed C string valid until result is freed; we copy immediately.
            Some(unsafe { CStr::from_ptr(text_ptr) }.to_string_lossy().into_owned())
        } else {
            None
        };
        Ok((pcm, rate, channels, text))
    }
}

impl Drop for NativeSession {
    fn drop(&mut self) {
        // SAFETY: handles were created by this session and are freed once, children first.
        unsafe {
            if !self.session.is_null() {
                (self.api.session_free)(self.session);
            }
            if !self.model.is_null() {
                (self.api.model_free)(self.model);
            }
            if !self.registry.is_null() {
                (self.api.registry_free)(self.registry);
            }
        }
    }
}

/// Probe only: load, check ABI, unload. Used by tests and `--backend native` startup.
pub fn probe_library(path: &Path) -> Result<u32, NativeError> {
    let api = Api::open(path)?;
    Ok(api.abi_packed())
}
