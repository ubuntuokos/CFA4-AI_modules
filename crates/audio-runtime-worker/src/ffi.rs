//! C declarations transcribed from audio.cpp v0.9.9 `include/audiocpp.h`
//! (commit `488cdc6f4b2e16ce01f000c5d93e717e70c0ff76`, Apache-2.0).
//! Only the entry points this worker calls. No code from upstream is copied.
//! The pinned header reports ABI 0.7.0 (`AUDIOCPP_ABI_VERSION_MINOR 7`).

#![allow(non_camel_case_types, dead_code)]

use std::os::raw::{c_char, c_int};

pub const AUDIOCPP_OK: c_int = 0;
pub const AUDIOCPP_ABI_VERSION_MAJOR: u32 = 0;
pub const AUDIOCPP_ABI_VERSION_MINOR_MIN: u32 = 7;

pub enum audiocpp_registry {}
pub enum audiocpp_model {}
pub enum audiocpp_session {}
pub enum audiocpp_options {}
pub enum audiocpp_request {}
pub enum audiocpp_result {}

#[repr(C)]
pub struct audiocpp_model_config {
    pub family_hint: *const c_char,
    pub config_id: *const c_char,
    pub weight_id: *const c_char,
    pub model_spec_override: *const c_char,
}

#[repr(C)]
pub struct audiocpp_backend_config {
    pub backend: *const c_char,
    pub device: c_int,
    pub threads: c_int,
}

pub type FnAbiVersion = unsafe extern "C" fn() -> u32;
pub type FnBuildVersion = unsafe extern "C" fn() -> *const c_char;
pub type FnLastError = unsafe extern "C" fn() -> *const c_char;
pub type FnRegistryCreate = unsafe extern "C" fn(*const c_char, *mut *mut audiocpp_registry) -> c_int;
pub type FnRegistryFree = unsafe extern "C" fn(*mut audiocpp_registry);
pub type FnModelLoad =
    unsafe extern "C" fn(*mut audiocpp_registry, *const c_char, *const audiocpp_model_config, *const audiocpp_options, *mut *mut audiocpp_model) -> c_int;
pub type FnModelFree = unsafe extern "C" fn(*mut audiocpp_model);
pub type FnSessionCreate = unsafe extern "C" fn(
    *const audiocpp_model,
    *const c_char,
    *const c_char,
    *const audiocpp_backend_config,
    *const audiocpp_options,
    *mut *mut audiocpp_session,
) -> c_int;
pub type FnSessionFree = unsafe extern "C" fn(*mut audiocpp_session);
pub type FnSessionRun = unsafe extern "C" fn(*mut audiocpp_session, *const audiocpp_request, *mut *mut audiocpp_result) -> c_int;
pub type FnRequestCreate = unsafe extern "C" fn() -> *mut audiocpp_request;
pub type FnRequestFree = unsafe extern "C" fn(*mut audiocpp_request);
pub type FnRequestSetText = unsafe extern "C" fn(*mut audiocpp_request, *const c_char, *const c_char) -> c_int;
pub type FnRequestSetOption = unsafe extern "C" fn(*mut audiocpp_request, *const c_char, *const c_char) -> c_int;
pub type FnRequestSetAudio = unsafe extern "C" fn(*mut audiocpp_request, *const f32, usize, c_int, c_int) -> c_int;
pub type FnResultFree = unsafe extern "C" fn(*mut audiocpp_result);
pub type FnResultAudio = unsafe extern "C" fn(*const audiocpp_result, *mut *const f32, *mut usize, *mut c_int, *mut c_int) -> c_int;
pub type FnResultText = unsafe extern "C" fn(*const audiocpp_result, *mut *const c_char, *mut *const c_char) -> c_int;
pub type FnRequestSetTextLanguage = unsafe extern "C" fn(*mut audiocpp_request, *const c_char) -> c_int;
pub type FnResultCount = unsafe extern "C" fn(*const audiocpp_result) -> usize;
pub type FnResultSegment = unsafe extern "C" fn(*const audiocpp_result, usize, *mut i64, *mut i64, *mut f32, *mut *const c_char) -> c_int;
pub type FnResultSpeakerTurn =
    unsafe extern "C" fn(*const audiocpp_result, usize, *mut i64, *mut i64, *mut *const c_char, *mut f32, *mut *const c_char) -> c_int;
pub type FnResultWord = unsafe extern "C" fn(*const audiocpp_result, usize, *mut *const c_char, *mut i64, *mut i64, *mut f32) -> c_int;

/// Packed ABI: `(major << 16) | (minor << 8) | patch`.
pub fn abi_major(packed: u32) -> u32 {
    packed >> 16
}

pub fn abi_minor(packed: u32) -> u32 {
    (packed >> 8) & 0xff
}

pub fn abi_accepted(packed: u32) -> bool {
    abi_major(packed) == AUDIOCPP_ABI_VERSION_MAJOR && abi_minor(packed) >= AUDIOCPP_ABI_VERSION_MINOR_MIN
}
