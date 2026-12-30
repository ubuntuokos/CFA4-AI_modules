//! Streamed inference as polled jobs (CFA4-DEV-OPENSET-LLM-002 H7): the loopback server answers
//! one request per connection, so a partial answer is read by polling. A job holds the chunks the
//! runtime has sent so far; nothing of a prompt or an answer is logged or written to disk.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use cfa4_ai_runtime_api::{InferenceChunk, InferenceStream, JobId, RuntimeError};
use tokio_util::sync::CancellationToken;

/// Jobs held at once, finished but unread ones included.
pub const MAX_JOBS: usize = 4;
/// Longest answer kept for one job, in bytes of text and JSON.
pub const MAX_JOB_BYTES: usize = 4 * 1024 * 1024;
/// Longest accepted job id.
const MAX_ID_LEN: usize = 128;

#[derive(Default)]
struct Job {
    chunks: Vec<InferenceChunk>,
    bytes: usize,
    done: bool,
    error: Option<RuntimeError>,
    cancel: CancellationToken,
}

/// What one poll returns: the chunks after the ones the caller already has.
pub struct Poll {
    pub chunks: Vec<InferenceChunk>,
    pub next: usize,
    pub done: bool,
    pub error: Option<RuntimeError>,
}

#[derive(Default, Clone)]
pub struct Jobs(Arc<Mutex<HashMap<JobId, Job>>>);

impl Jobs {
    fn lock(&self) -> MutexGuard<'_, HashMap<JobId, Job>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the slot of a new job before the runtime starts, so a second job with the same id and
    /// a job over the limit are refused without running anything.
    pub fn reserve(&self, id: &JobId) -> Result<CancellationToken, RuntimeError> {
        if id.is_empty() || id.len() > MAX_ID_LEN {
            return Err(RuntimeError::InvalidRequest("bad job id".into()));
        }
        let mut jobs = self.lock();
        if jobs.get(id).is_some_and(|j| !j.done) {
            return Err(RuntimeError::InvalidRequest("this job id is already running".into()));
        }
        if jobs.len() >= MAX_JOBS {
            // Answers nobody came back for make room first.
            jobs.retain(|_, j| !j.done);
        }
        if jobs.len() >= MAX_JOBS {
            return Err(RuntimeError::ResourceRejected("too many inference jobs".into()));
        }
        let job = Job::default();
        let cancel = job.cancel.clone();
        jobs.insert(id.clone(), job);
        Ok(cancel)
    }

    /// Forgets a job whose start failed.
    pub fn release(&self, id: &JobId) {
        self.lock().remove(id);
    }

    pub fn cancel(&self, id: &JobId) {
        if let Some(job) = self.lock().get(id) {
            job.cancel.cancel();
        }
    }

    /// Collects the stream into the job until it ends. A stream that ends without a `Final` chunk is
    /// a failure (see [`InferenceChunk`]).
    pub async fn collect(self, id: JobId, mut stream: InferenceStream) {
        loop {
            let item = stream.recv().await;
            let mut jobs = self.lock();
            let Some(job) = jobs.get_mut(&id) else { return };
            match item {
                Some(Ok(chunk)) => {
                    job.bytes = job.bytes.saturating_add(chunk_bytes(&chunk));
                    if job.bytes > MAX_JOB_BYTES {
                        job.cancel.cancel();
                        job.error = Some(RuntimeError::ResourceRejected("the answer is too long".into()));
                    } else {
                        job.done = matches!(chunk, InferenceChunk::Final { .. });
                        job.chunks.push(chunk);
                    }
                }
                Some(Err(e)) => job.error = Some(e),
                None => job.error = Some(RuntimeError::EngineCrashed("the answer ended without a final result".into())),
            }
            if job.error.is_some() {
                job.done = true;
            }
            if job.done {
                return;
            }
        }
    }

    /// The chunks from `after` on. A finished job is forgotten once this has returned it.
    pub fn poll(&self, id: &JobId, after: usize) -> Result<Poll, RuntimeError> {
        let mut jobs = self.lock();
        let Some(job) = jobs.get(id) else {
            return Err(RuntimeError::InvalidRequest("no such job".into()));
        };
        let out =
            Poll { chunks: job.chunks.get(after..).map(<[_]>::to_vec).unwrap_or_default(), next: job.chunks.len(), done: job.done, error: job.error.clone() };
        if job.done {
            jobs.remove(id);
        }
        Ok(out)
    }
}

fn chunk_bytes(chunk: &InferenceChunk) -> usize {
    match chunk {
        InferenceChunk::Text { delta } => delta.len(),
        InferenceChunk::Json { delta } => delta.to_string().len(),
        InferenceChunk::Final { .. } => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_limited_and_finished_ones_make_room() {
        let jobs = Jobs::default();
        for i in 0..MAX_JOBS {
            jobs.reserve(&format!("j{i}")).unwrap();
        }
        assert!(matches!(jobs.reserve(&"x".into()), Err(RuntimeError::ResourceRejected(_))));
        assert!(matches!(jobs.reserve(&"j0".into()), Err(RuntimeError::InvalidRequest(_))));
        jobs.lock().get_mut("j0").unwrap().done = true;
        jobs.reserve(&"x".into()).unwrap();
        assert!(jobs.poll(&"j0".into(), 0).is_err());
        assert!(jobs.reserve(&String::new()).is_err());
        assert!(jobs.reserve(&"a".repeat(MAX_ID_LEN + 1)).is_err());
    }

    #[tokio::test]
    async fn an_endless_answer_is_cut_and_cancelled() {
        let jobs = Jobs::default();
        let cancel = jobs.reserve(&"j".into()).unwrap();
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let collecting = tokio::spawn(jobs.clone().collect("j".into(), rx));
        let delta = "a".repeat(MAX_JOB_BYTES / 2 + 1);
        for _ in 0..2 {
            tx.send(Ok(InferenceChunk::Text { delta: delta.clone() })).await.unwrap();
        }
        collecting.await.unwrap();
        assert!(cancel.is_cancelled());
        let poll = jobs.poll(&"j".into(), 0).unwrap();
        assert!(poll.done && matches!(poll.error, Some(RuntimeError::ResourceRejected(_))));
        assert_eq!(poll.chunks.len(), 1);
    }
}
