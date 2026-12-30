//! JSON-lines protocol between the adapter and `cfa4-audio-runtime-worker`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Protocol version spoken on stdin/stdout.
pub const PROTOCOL: u32 = 1;
/// Longest accepted line.
pub const MAX_LINE: usize = 1024 * 1024;

/// Adapter to worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToWorker {
    Hello {
        id: u64,
        protocol: u32,
    },
    Load {
        id: u64,
        model_id: String,
        path: String,
        task: String,
    },
    Unload {
        id: u64,
        model_id: String,
    },
    Run {
        id: u64,
        job_id: String,
        model_id: String,
        task: String,
        text: Option<String>,
        language: Option<String>,
        shm_in: Option<String>,
        shm_out: Option<String>,
        sample_rate: u32,
        channels: u16,
        /// Request options of generation models (`lyrics`, `seed`, `bpm`, …).
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        options: BTreeMap<String, String>,
    },
    Cancel {
        id: u64,
        job_id: String,
    },
    Shutdown {
        id: u64,
    },
    /// Test-only: the worker abort()s when started with `--allow-crash-test`.
    CrashTest {
        id: u64,
    },
}

/// Worker to adapter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkerEvent {
    Ready {
        id: u64,
        reply_to: u64,
        protocol: u32,
        backend: String,
        abi: Option<String>,
    },
    Loaded {
        id: u64,
        reply_to: u64,
        model_id: String,
    },
    Unloaded {
        id: u64,
        reply_to: u64,
        model_id: String,
    },
    Result {
        id: u64,
        reply_to: u64,
        job_id: String,
        shm_out: Option<String>,
        frames: u64,
        sample_rate: u32,
        channels: u16,
        text: Option<String>,
        json: Option<serde_json::Value>,
    },
    Cancelled {
        id: u64,
        reply_to: u64,
        job_id: String,
    },
    Error {
        id: u64,
        reply_to: Option<u64>,
        job_id: Option<String>,
        code: String,
        message: String,
    },
    Bye {
        id: u64,
        reply_to: u64,
    },
}

impl ToWorker {
    pub fn id(&self) -> u64 {
        match self {
            Self::Hello { id, .. }
            | Self::Load { id, .. }
            | Self::Unload { id, .. }
            | Self::Run { id, .. }
            | Self::Cancel { id, .. }
            | Self::Shutdown { id, .. }
            | Self::CrashTest { id } => *id,
        }
    }
}
