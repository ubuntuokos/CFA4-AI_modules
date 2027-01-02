//! The only module of this crate with `unsafe`: load `libaudiocpp` at run time and call it.
//! Safe wrappers return `Result`. No panic crosses the FFI boundary.

#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::Path;
use std::ptr;
use std::sync::Arc;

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
    request_set_text_language: FnRequestSetTextLanguage,
    segment_count: FnResultCount,
    result_segment: FnResultSegment,
    turn_count: FnResultCount,
    result_turn: FnResultSpeakerTurn,
    word_count: FnResultCount,
    result_word: FnResultWord,
}

/// Most segments, words or speaker turns one result may carry.
const MAX_ITEMS: usize = 100_000;

/// A time span in samples of the input audio.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Span {
    pub start_sample: i64,
    pub end_sample: i64,
    pub confidence: f32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Word {
    pub word: String,
    pub start_sample: i64,
    pub end_sample: i64,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Turn {
    pub speaker_id: String,
    pub start_sample: i64,
    pub end_sample: i64,
    pub confidence: f32,
    pub text: String,
}

/// Everything copied out of one native result.
#[derive(Debug, Default)]
pub struct NativeResult {
    pub pcm: Vec<f32>,
    pub sample_rate: i32,
    pub channels: i32,
    pub text: Option<String>,
    pub language: Option<String>,
    pub segments: Vec<Span>,
    pub words: Vec<Word>,
    pub speaker_turns: Vec<Turn>,
}

/// What one run feeds the engine.
#[derive(Debug, Default)]
pub struct NativeInput<'a> {
    pub text: Option<&'a str>,
    pub language: Option<&'a str>,
    /// Interleaved samples, sample rate, channel count.
    pub audio: Option<(&'a [f32], i32, i32)>,
    pub options: Option<&'a BTreeMap<String, String>>,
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
                request_set_text_language: symbol(&lib, b"audiocpp_request_set_text_language\0")?,
                segment_count: symbol(&lib, b"audiocpp_result_segment_count\0")?,
                result_segment: symbol(&lib, b"audiocpp_result_segment\0")?,
                turn_count: symbol(&lib, b"audiocpp_result_speaker_turn_count\0")?,
                result_turn: symbol(&lib, b"audiocpp_result_speaker_turn\0")?,
                word_count: symbol(&lib, b"audiocpp_result_word_count\0")?,
                result_word: symbol(&lib, b"audiocpp_result_word\0")?,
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

fn c_string(s: &str) -> Result<CString, NativeError> {
    CString::new(s).map_err(|e| NativeError::Runtime(e.to_string()))
}

/// Copies a borrowed C string; null becomes empty.
///
/// # Safety
/// `p` must be null or a NUL-terminated string that is valid during the call.
unsafe fn owned(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        // SAFETY: non-null and NUL-terminated per the caller's contract.
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

/// A loaded model. The session is created for the first run and replaced when the task
/// changes; the model stays loaded until the value is dropped.
pub struct NativeModel {
    api: Arc<Api>,
    registry: *mut audiocpp_registry,
    model: *mut audiocpp_model,
    session: Option<(String, *mut audiocpp_session)>,
}

// SAFETY: the C API forbids concurrent use of one handle; this worker owns the handles on one
// thread and never shares them. `Send` only moves the unique owner to that worker thread.
unsafe impl Send for NativeModel {}

impl NativeModel {
    pub fn load(api: Arc<Api>, model_path: &Path) -> Result<Self, NativeError> {
        let path = CString::new(model_path.to_string_lossy().as_bytes()).map_err(|e| NativeError::Runtime(e.to_string()))?;
        let mut registry = ptr::null_mut();
        // SAFETY: out pointer is valid; config_path NULL selects the default loader set.
        api.check(unsafe { (api.registry_create)(ptr::null(), &mut registry) })?;
        if registry.is_null() {
            return Err(NativeError::Runtime("registry_create returned null".into()));
        }
        let mut model = ptr::null_mut();
        // SAFETY: registry is the handle we just created; path is a valid C string; config/options NULL is allowed.
        let status = unsafe { (api.model_load)(registry, path.as_ptr(), ptr::null(), ptr::null(), &mut model) };
        // From here `Drop` frees whatever was created.
        let loaded = Self { api, registry, model, session: None };
        loaded.api.check(status)?;
        if loaded.model.is_null() {
            return Err(NativeError::Runtime("model_load returned null".into()));
        }
        Ok(loaded)
    }

    fn free_session(&mut self) {
        if let Some((_, session)) = self.session.take() {
            // SAFETY: created by `session_for` and removed from `self` first, so freed once.
            unsafe { (self.api.session_free)(session) };
        }
    }

    fn session_for(&mut self, task: &str) -> Result<*mut audiocpp_session, NativeError> {
        if let Some((current, session)) = &self.session
            && current == task
        {
            return Ok(*session);
        }
        self.free_session();
        let task_c = c_string(task)?;
        let mode = c_string("offline")?;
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
        let status = unsafe { (self.api.session_create)(self.model, task_c.as_ptr(), mode.as_ptr(), &backend, ptr::null(), &mut session) };
        self.api.check(status)?;
        if session.is_null() {
            return Err(NativeError::Runtime("session_create returned null".into()));
        }
        self.session = Some((task.to_string(), session));
        Ok(session)
    }

    pub fn run(&mut self, task: &str, input: &NativeInput<'_>) -> Result<NativeResult, NativeError> {
        let session = self.session_for(task)?;
        // SAFETY: request_create returns an owned handle or null.
        let req = unsafe { (self.api.request_create)() };
        if req.is_null() {
            return Err(NativeError::Runtime("request_create returned null".into()));
        }
        let outcome = self.run_request(session, req, input);
        // SAFETY: `req` is the handle created above and is freed exactly once.
        unsafe { (self.api.request_free)(req) };
        outcome
    }

    fn run_request(&self, session: *mut audiocpp_session, req: *mut audiocpp_request, input: &NativeInput<'_>) -> Result<NativeResult, NativeError> {
        let language = input.language.filter(|l| !l.is_empty()).map(c_string).transpose()?;
        if let Some((samples, sample_rate, channels)) = input.audio {
            if sample_rate <= 0 || channels <= 0 {
                return Err(NativeError::Runtime("sample_rate and channels must be positive".into()));
            }
            let frames = samples.len() / (channels as usize);
            // SAFETY: samples live for the call; the C API copies them.
            self.api.check(unsafe { (self.api.request_set_audio)(req, samples.as_ptr(), frames, sample_rate, channels) })?;
            // The transcript (alignment) and its language go separately: `set_text`'s language
            // argument also writes an option that strict ASR families refuse.
            if let Some(text) = input.text {
                let text = c_string(text)?;
                // SAFETY: `req` is live; the C string is valid for the call.
                self.api.check(unsafe { (self.api.request_set_text)(req, text.as_ptr(), ptr::null()) })?;
            }
            if let Some(language) = &language {
                // SAFETY: `req` is live; the C string is valid for the call.
                self.api.check(unsafe { (self.api.request_set_text_language)(req, language.as_ptr()) })?;
            }
        } else {
            let text = c_string(input.text.unwrap_or(""))?;
            let lang_ptr = language.as_ref().map_or(ptr::null(), |s| s.as_ptr());
            // SAFETY: `req` is live; text/lang pointers stay valid for the call.
            self.api.check(unsafe { (self.api.request_set_text)(req, text.as_ptr(), lang_ptr) })?;
        }
        if let Some(options) = input.options {
            self.set_options(req, options)?;
        }
        let mut result = ptr::null_mut();
        // SAFETY: session and request are live handles owned by this worker.
        let run = unsafe { (self.api.session_run)(session, req, &mut result) };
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
            let key = c_string(key)?;
            let value = c_string(value)?;
            // SAFETY: `req` is live and owned by the caller; the C API copies both strings.
            self.api.check(unsafe { (self.api.request_set_option)(req, key.as_ptr(), value.as_ptr()) })?;
        }
        Ok(())
    }

    fn count(&self, f: FnResultCount, result: *mut audiocpp_result) -> Result<usize, NativeError> {
        // SAFETY: `f` is one of the count accessors of the loaded library; result is live.
        let n = unsafe { f(result) };
        if n > MAX_ITEMS {
            return Err(NativeError::Runtime("too many items in the result".into()));
        }
        Ok(n)
    }

    fn copy_result(&self, result: *mut audiocpp_result) -> Result<NativeResult, NativeError> {
        let mut out = NativeResult::default();
        let mut samples_ptr: *const f32 = ptr::null();
        let mut frames: usize = 0;
        let (mut rate, mut channels) = (0i32, 0i32);
        // SAFETY: result is live until the caller frees it; out pointers are valid.
        let audio_status = unsafe { (self.api.result_audio)(result, &mut samples_ptr, &mut frames, &mut rate, &mut channels) };
        if audio_status == AUDIOCPP_OK && !samples_ptr.is_null() && channels > 0 {
            let n = frames.checked_mul(channels as usize).ok_or_else(|| NativeError::Runtime("audio size overflow".into()))?;
            if n > (1 << 28) {
                return Err(NativeError::Runtime("audio result too large".into()));
            }
            // SAFETY: the C API guarantees `samples_ptr` is valid for `frames * channels` floats until result is freed.
            out.pcm.extend_from_slice(unsafe { std::slice::from_raw_parts(samples_ptr, n) });
            out.sample_rate = rate;
            out.channels = channels;
        }
        let (mut text_ptr, mut lang_ptr): (*const c_char, *const c_char) = (ptr::null(), ptr::null());
        // SAFETY: result is live; out pointers are valid. Missing text returns NOT_AVAILABLE.
        if unsafe { (self.api.result_text)(result, &mut text_ptr, &mut lang_ptr) } == AUDIOCPP_OK && !text_ptr.is_null() {
            // SAFETY: borrowed C strings valid until result is freed; copied immediately.
            let (text, language) = unsafe { (owned(text_ptr), owned(lang_ptr)) };
            out.text = Some(text);
            out.language = Some(language).filter(|l| !l.is_empty());
        }
        for i in 0..self.count(self.api.segment_count, result)? {
            let (mut start_sample, mut end_sample, mut confidence, mut text) = (0i64, 0i64, 0f32, ptr::null());
            // SAFETY: `i` is below the count; out pointers are valid for the call.
            self.api.check(unsafe { (self.api.result_segment)(result, i, &mut start_sample, &mut end_sample, &mut confidence, &mut text) })?;
            // SAFETY: borrowed C string valid until result is freed.
            out.segments.push(Span { start_sample, end_sample, confidence, text: unsafe { owned(text) } });
        }
        for i in 0..self.count(self.api.word_count, result)? {
            let (mut word, mut start_sample, mut end_sample, mut confidence) = (ptr::null(), 0i64, 0i64, 0f32);
            // SAFETY: `i` is below the count; out pointers are valid for the call.
            self.api.check(unsafe { (self.api.result_word)(result, i, &mut word, &mut start_sample, &mut end_sample, &mut confidence) })?;
            // SAFETY: borrowed C string valid until result is freed.
            out.words.push(Word { word: unsafe { owned(word) }, start_sample, end_sample, confidence });
        }
        for i in 0..self.count(self.api.turn_count, result)? {
            let (mut start_sample, mut end_sample, mut speaker, mut confidence, mut text) = (0i64, 0i64, ptr::null(), 0f32, ptr::null());
            // SAFETY: `i` is below the count; out pointers are valid for the call.
            self.api.check(unsafe { (self.api.result_turn)(result, i, &mut start_sample, &mut end_sample, &mut speaker, &mut confidence, &mut text) })?;
            // SAFETY: borrowed C strings valid until result is freed.
            let (speaker_id, text) = unsafe { (owned(speaker), owned(text)) };
            out.speaker_turns.push(Turn { speaker_id, start_sample, end_sample, confidence, text });
        }
        Ok(out)
    }
}

impl Drop for NativeModel {
    fn drop(&mut self) {
        self.free_session();
        // SAFETY: handles were created by `load` and are freed once, children first.
        // Freeing NULL is a no-op in this C API.
        unsafe {
            (self.api.model_free)(self.model);
            (self.api.registry_free)(self.registry);
        }
    }
}

/// Probe only: load, check ABI, unload. Used by tests and `--backend native` startup.
pub fn probe_library(path: &Path) -> Result<u32, NativeError> {
    let api = Api::open(path)?;
    Ok(api.abi_packed())
}
