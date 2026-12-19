//! The worker protocol: one JSON object per line, in both directions.
//!
//! This is the training worker contract of gate TR-F1 (`train-worker/1`). It is local to this
//! crate because the SDK's media protocol (`cfa4-ai-protocol`) has no training messages; a
//! promotion into the SDK is a separate SDK change with its own version (plan section 3).
//! The worker is untrusted: every line is size-bounded, unknown fields are refused, and every
//! number and file name is checked before the core acts on it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::TrainError;

/// The protocol version the core speaks.
pub const PROTOCOL: u32 = 1;
/// A line longer than this is a protocol violation (the worker is killed).
pub const MAX_LINE: usize = 1 << 20;
/// Longest accepted worker message text.
const MAX_TEXT: usize = 4096;

/// A checkpoint the run restarts from. The paths are absolute and inside the run directory; the
/// core verified the SHA-256 values before sending them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResumeFrom {
    pub step: u64,
    pub weights_path: String,
    pub weights_sha256: String,
    pub optimizer_path: String,
    pub optimizer_sha256: String,
}

/// What the worker is asked to train.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartSpec {
    pub job_id: String,
    pub run_id: String,
    pub seed: u64,
    pub total_steps: u64,
    /// A checkpoint every this many steps (at least 1).
    pub checkpoint_every: u64,
    /// The run directory: the worker writes `*.part` files here and nowhere else.
    pub out_dir: String,
    pub params: Value,
    pub resume: Option<ResumeFrom>,
}

/// Core to worker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToWorker {
    Hello {
        protocol: u32,
    },
    Start(Box<StartSpec>),
    /// Save a checkpoint, report `paused`, and exit.
    Pause,
    /// Save a checkpoint now and keep training.
    SaveCheckpoint,
    /// Stop without a checkpoint.
    Stop,
    Shutdown,
}

/// Worker to core.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum FromWorker {
    Ready {
        protocol: u32,
        worker: String,
        version: String,
        features: Vec<String>,
    },
    Progress {
        step: u64,
        total_steps: u64,
        loss: f64,
        lr: f64,
        tokens_per_s: f64,
    },
    /// `<weights_file>.part` and `<optimizer_file>.part` exist in the run directory.
    CheckpointWritten {
        step: u64,
        weights_file: String,
        optimizer_file: Option<String>,
    },
    Paused {
        step: u64,
    },
    Finished {
        step: u64,
    },
    Error {
        code: String,
        message: String,
        retryable: bool,
    },
}

/// Encode a command as one line (with the trailing newline).
pub fn encode(message: &ToWorker) -> Result<Vec<u8>, TrainError> {
    let mut line = serde_json::to_vec(message).map_err(|e| TrainError::protocol(e.to_string()))?;
    line.push(b'\n');
    Ok(line)
}

/// Decode and validate one line from the worker.
pub fn decode(line: &[u8]) -> Result<FromWorker, TrainError> {
    if line.len() > MAX_LINE {
        return Err(TrainError::protocol("line too long"));
    }
    let message: FromWorker = serde_json::from_slice(line).map_err(|e| TrainError::protocol(format!("bad message: {e}")))?;
    validate(&message)?;
    Ok(message)
}

fn validate(message: &FromWorker) -> Result<(), TrainError> {
    match message {
        FromWorker::Ready { worker, version, features, .. } => {
            check_text("worker", worker)?;
            check_text("version", version)?;
            if features.len() > 64 {
                return Err(TrainError::protocol("too many features"));
            }
            features.iter().try_for_each(|f| check_text("feature", f))
        }
        FromWorker::Progress { step, total_steps, loss, lr, tokens_per_s } => {
            if step > total_steps {
                return Err(TrainError::protocol("progress step beyond total_steps"));
            }
            if ![loss, lr, tokens_per_s].iter().all(|v| v.is_finite()) {
                return Err(TrainError::protocol("progress number is not finite"));
            }
            Ok(())
        }
        FromWorker::CheckpointWritten { weights_file, optimizer_file, .. } => {
            check_file_name(weights_file)?;
            optimizer_file.as_deref().map_or(Ok(()), check_file_name)
        }
        FromWorker::Paused { .. } | FromWorker::Finished { .. } => Ok(()),
        FromWorker::Error { code, message, .. } => {
            check_text("code", code)?;
            check_text("message", message)
        }
    }
}

fn check_text(field: &str, value: &str) -> Result<(), TrainError> {
    if value.len() > MAX_TEXT || value.contains('\0') {
        return Err(TrainError::protocol(format!("{field} is too long or has a NUL")));
    }
    Ok(())
}

/// A file name the worker names must be one plain component of the run directory.
pub fn check_file_name(name: &str) -> Result<(), TrainError> {
    let ok = !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.ends_with(".part")
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if ok { Ok(()) } else { Err(TrainError::protocol(format!("refusing file name `{name}`"))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_progress_line_round_trips_and_bad_ones_are_refused() {
        let ok = br#"{"type":"progress","step":3,"total_steps":10,"loss":1.5,"lr":0.1,"tokens_per_s":0.0}"#;
        assert!(matches!(decode(ok), Ok(FromWorker::Progress { step: 3, .. })));
        assert!(decode(br#"{"type":"progress","step":11,"total_steps":10,"loss":1.5,"lr":0.1,"tokens_per_s":0.0}"#).is_err());
        assert!(decode(br#"{"type":"progress","step":1,"total_steps":10,"loss":1.5,"lr":0.1,"tokens_per_s":0.0,"x":1}"#).is_err(), "unknown field");
        assert!(decode(br#"{"type":"teleport"}"#).is_err());
        assert!(decode(b"not json").is_err());
        assert!(decode(&vec![b' '; MAX_LINE + 1]).is_err());
    }

    #[test]
    fn a_worker_may_name_only_plain_files() {
        for bad in ["", "../x", "a/b", ".hidden", "x.part", "a b", "a\0b"] {
            assert!(check_file_name(bad).is_err(), "{bad:?}");
        }
        assert!(check_file_name("ckpt-00000010.safetensors").is_ok());
    }

    #[test]
    fn commands_are_one_line() {
        let line = encode(&ToWorker::Hello { protocol: PROTOCOL }).unwrap_or_default();
        assert_eq!(line, b"{\"type\":\"hello\",\"protocol\":1}\n");
    }
}
