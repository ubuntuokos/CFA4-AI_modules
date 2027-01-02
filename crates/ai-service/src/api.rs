//! JSON routes over the runtime traits. Every route except `GET /health` needs the bearer token.
//! The licence-acceptance route is reachable only with the service token, which only the editor
//! engine holds; there the command is `human_only` (R5.12), so accepting a model licence stays a
//! human decision taken in the GUI.

use std::sync::Arc;

use cfa4_ai_runtime_api::*;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::{
    hardware::{CardSwitches, apply_switches},
    jobs::{Jobs, Poll},
    onnx_jobs::{OnnxJobs, OnnxStart},
    recon_jobs::{ReconJobs, ReconStart},
    server::Request,
    views,
};

const KNOWN: [&str; 27] = [
    "/health",
    "/v1/status",
    "/v1/runtime/start",
    "/v1/runtime/stop",
    "/v1/devices",
    "/v1/hardware",
    "/v1/models",
    "/v1/models/register",
    "/v1/models/load",
    "/v1/models/unload",
    "/v1/models/accept-license",
    "/v1/infer",
    "/v1/infer/start",
    "/v1/infer/poll",
    "/v1/cancel",
    "/v1/jobs/start",
    "/v1/jobs/status",
    "/v1/jobs/cancel",
    "/v1/jobs/accept-engine",
    "/v1/gpu/decisions",
    "/v1/gpu/experience",
    "/v1/gpu/policies",
    "/v1/gpu/policies/decide",
    "/v1/gpu/export",
    "/v1/overview",
    "/v1/cache/delete",
    "/v1/cache/limit",
];

/// Records the user's acceptance of one model's licence. Reachable only through the service token,
/// which the editor engine holds: the engine's `aiRuntime.acceptLicense` is `human_only` (R5.12),
/// so automation cannot reach this route through the editor.
pub type AcceptLicense = dyn Fn(&str) -> Result<(), RuntimeError> + Send + Sync;

pub struct Service {
    pub runtime: Arc<dyn InferenceRuntime>,
    pub registry: Arc<dyn ModelRegistry>,
    pub accept_license: Arc<AcceptLicense>,
    pub hardware: Arc<dyn HardwareProvider>,
    pub rt: tokio::runtime::Handle,
    /// Streamed answers waiting to be polled.
    pub jobs: Jobs,
    /// ONNX jobs run by the job runner and the ONNX worker.
    pub onnx: Arc<OnnxJobs>,
    /// 3D reconstructions run by the job runner and the reconstruction worker.
    pub recon: Arc<ReconJobs>,
}

#[derive(Deserialize)]
struct LoadBody {
    model_id: ModelId,
    #[serde(default)]
    device: Option<DeviceId>,
}

#[derive(Deserialize)]
struct ModelBody {
    model_id: ModelId,
}

#[derive(Deserialize)]
struct JobBody {
    job_id: JobId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EngineBody {
    sha256: String,
}

#[derive(Deserialize)]
struct CacheKeyBody {
    key: String,
}

#[derive(Deserialize)]
struct CacheLimitBody {
    limit_bytes: u64,
}

#[derive(Deserialize)]
struct PollBody {
    job_id: JobId,
    /// Chunks the caller already has.
    #[serde(default)]
    after: usize,
}

fn error_kind(e: &RuntimeError) -> (&'static str, u16) {
    match e {
        RuntimeError::RuntimeUnavailable => ("runtime_unavailable", 503),
        RuntimeError::StartupFailed(_) => ("startup_failed", 503),
        RuntimeError::ModelIncompatible(_) => ("model_incompatible", 400),
        RuntimeError::ModelIntegrity(_) => ("model_integrity", 400),
        RuntimeError::LicenseRequired(_) => ("license_required", 400),
        RuntimeError::ResourceRejected(_) => ("resource_rejected", 400),
        RuntimeError::DeviceUnavailable(_) => ("device_unavailable", 400),
        RuntimeError::InvalidRequest(_) => ("invalid_request", 400),
        RuntimeError::Timeout => ("timeout", 503),
        RuntimeError::Cancelled => ("cancelled", 400),
        RuntimeError::EngineCrashed(_) => ("engine_crashed", 503),
        RuntimeError::AdapterIncompatible(_) => ("adapter_incompatible", 400),
        RuntimeError::SecurityRejected(_) => ("security_rejected", 400),
        RuntimeError::Internal(_) => ("internal", 500),
    }
}

pub(crate) fn fail(e: &RuntimeError) -> (u16, String) {
    let (kind, status) = error_kind(e);
    (status, json!({"error": {"kind": kind, "message": e.to_string()}}).to_string())
}

pub(crate) fn bad(msg: &str) -> (u16, String) {
    (400, json!({"error": {"kind": "invalid_request", "message": msg}}).to_string())
}

pub(crate) fn ok<T: serde::Serialize>(v: &T) -> (u16, String) {
    match serde_json::to_string(v) {
        Ok(s) => (200, s),
        Err(e) => fail(&RuntimeError::Internal(e.to_string())),
    }
}

pub(crate) fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, (u16, String)> {
    serde_json::from_slice(body).map_err(|e| bad(&format!("bad JSON body: {e}")))
}

impl Service {
    /// Routes one request. Blocking: call from a connection thread, not from inside the runtime.
    pub fn handle(&self, req: &Request) -> (u16, String) {
        if req.method == "GET" && req.path == "/health" {
            return (200, json!({"ok": true}).to_string());
        }
        if !req.authorised {
            return (401, json!({"error": {"kind": "unauthorised", "message": "missing or wrong token"}}).to_string());
        }
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.rt.block_on(self.route(req))));
        r.unwrap_or_else(|_| fail(&RuntimeError::Internal("handler panicked".into())))
    }

    async fn hardware_report(&self, switches: &CardSwitches) -> (u16, String) {
        match self.hardware.probe().await {
            Ok(mut report) => match apply_switches(&mut report, switches) {
                Ok(()) => ok(&report),
                Err(m) => bad(&m),
            },
            Err(e) => fail(&e.into()),
        }
    }

    async fn route(&self, req: &Request) -> (u16, String) {
        let none = CancellationToken::new;
        // Only the decision list takes a query; every other route is matched as sent.
        let (path, query) = match req.path.split_once('?') {
            Some((path, query)) if path == "/v1/gpu/decisions" => (path, query),
            _ => (req.path.as_str(), ""),
        };
        match (req.method.as_str(), path) {
            ("GET", "/v1/gpu/decisions") => self.gpu_decisions(query).await,
            ("GET", "/v1/gpu/experience") => self.gpu_experience().await,
            ("GET", "/v1/gpu/policies") => self.gpu_policies().await,
            ("POST", "/v1/gpu/policies/decide") => self.gpu_decide_policy(&req.body).await,
            ("POST", "/v1/gpu/export") => self.gpu_export(&req.body).await,
            ("GET", "/v1/status") => match self.runtime.health().await {
                Ok(h) => ok(&h),
                Err(RuntimeError::RuntimeUnavailable) => (200, json!({"state": "not_running"}).to_string()),
                Err(e) => fail(&e),
            },
            ("POST", "/v1/runtime/start") => match parse::<RuntimeConfig>(&req.body) {
                Ok(c) => self.runtime.start(c).await.map_or_else(|e| fail(&e), |h| ok(&h)),
                Err(r) => r,
            },
            ("POST", "/v1/runtime/stop") => self.runtime.shutdown().await.map_or_else(|e| fail(&e), |()| (200, json!({"ok": true}).to_string())),
            ("GET", "/v1/devices") => self.runtime.enumerate_devices().await.map_or_else(|e| fail(&e), |d| ok(&d)),
            ("GET", "/v1/hardware") => self.hardware_report(&CardSwitches::default()).await,
            ("POST", "/v1/hardware") => match parse::<CardSwitches>(&req.body) {
                Ok(s) => self.hardware_report(&s).await,
                Err(r) => r,
            },
            ("GET", "/v1/models") => self.registry.list().await.map_or_else(|e| fail(&e), |m| ok(&m)),
            ("POST", "/v1/models/register") => match parse::<ModelManifest>(&req.body) {
                Ok(m) => self.registry.register_local(m).await.map_or_else(|e| fail(&e), |id| (200, json!({"model_id": id}).to_string())),
                Err(r) => r,
            },
            ("POST", "/v1/models/load") => match parse::<LoadBody>(&req.body) {
                Ok(b) => self.runtime.load_model(&b.model_id, b.device, none()).await.map_or_else(|e| fail(&e), |s| ok(&s)),
                Err(r) => r,
            },
            ("POST", "/v1/models/unload") => match parse::<ModelBody>(&req.body) {
                Ok(b) => self.runtime.unload_model(&b.model_id).await.map_or_else(|e| fail(&e), |()| (200, json!({"ok": true}).to_string())),
                Err(r) => r,
            },
            ("POST", "/v1/models/accept-license") => match parse::<ModelBody>(&req.body) {
                Ok(b) => (self.accept_license)(&b.model_id).map_or_else(|e| fail(&e), |()| (200, json!({"ok": true}).to_string())),
                Err(r) => r,
            },
            ("POST", "/v1/infer") => match parse::<InferenceRequest>(&req.body) {
                Ok(r) => self.runtime.submit(r, none()).await.map_or_else(|e| fail(&e), |o| ok(&o)),
                Err(r) => r,
            },
            ("POST", "/v1/infer/start") => match parse::<InferenceRequest>(&req.body) {
                Ok(r) => self.start_job(r).await,
                Err(r) => r,
            },
            ("POST", "/v1/infer/poll") => match parse::<PollBody>(&req.body) {
                Ok(b) => self.jobs.poll(&b.job_id, b.after).map_or_else(|e| fail(&e), |p| poll_reply(&p)),
                Err(r) => r,
            },
            ("POST", "/v1/cancel") => match parse::<JobBody>(&req.body) {
                Ok(b) => {
                    self.jobs.cancel(&b.job_id);
                    self.runtime.cancel_job(&b.job_id).await.map_or_else(|e| fail(&e), |()| (200, json!({"ok": true}).to_string()))
                }
                Err(r) => r,
            },
            ("POST", "/v1/jobs/start") => self.start_background_job(&req.body).await,
            ("POST", "/v1/jobs/status") => match parse::<JobBody>(&req.body) {
                Ok(b) if self.recon.has(&b.job_id) => self.recon.status(&b.job_id).map_or_else(|e| fail(&e), |s| ok(&s)),
                Ok(b) => self.onnx.status(&b.job_id).map_or_else(|e| fail(&e), |s| ok(&s)),
                Err(r) => r,
            },
            ("POST", "/v1/jobs/cancel") => match parse::<JobBody>(&req.body) {
                Ok(b) => {
                    let done = if self.recon.has(&b.job_id) { self.recon.cancel(&b.job_id) } else { self.onnx.cancel(&b.job_id) };
                    done.map_or_else(|e| fail(&e), |()| (200, json!({"ok": true}).to_string()))
                }
                Err(r) => r,
            },
            // The editor calls this only from a `human_only` command (R5.12), as for model licences.
            ("POST", "/v1/jobs/accept-engine") => match parse::<EngineBody>(&req.body) {
                Ok(b) => self.recon.accept_engine(&b.sha256).await.map_or_else(|e| fail(&e), |()| (200, json!({"ok": true}).to_string())),
                Err(r) => r,
            },
            ("GET", "/v1/overview") => match self.onnx.store().await {
                Ok(ai) => views::overview(ai).await.map_or_else(|e| fail(&e), |v| ok(&v)),
                Err(e) => fail(&e),
            },
            ("POST", "/v1/cache/delete") => match parse::<CacheKeyBody>(&req.body) {
                Ok(b) => match self.onnx.store().await {
                    Ok(ai) => views::delete_cache_entry(ai, &b.key).await.map_or_else(|e| fail(&e), |v| ok(&v)),
                    Err(e) => fail(&e),
                },
                Err(r) => r,
            },
            ("POST", "/v1/cache/limit") => match parse::<CacheLimitBody>(&req.body) {
                Ok(b) => match self.onnx.store().await {
                    Ok(ai) => views::limit_cache(ai, b.limit_bytes).await.map_or_else(|e| fail(&e), |v| ok(&v)),
                    Err(e) => fail(&e),
                },
                Err(r) => r,
            },
            (_, p) if KNOWN.contains(&p) => (405, json!({"error": {"kind": "method_not_allowed", "message": "method not allowed"}}).to_string()),
            _ => (404, json!({"error": {"kind": "not_found", "message": "no such route"}}).to_string()),
        }
    }

    /// `/v1/jobs/start`: `kind` is `onnx` (also when absent) or `reconstruction`.
    async fn start_background_job(&self, body: &[u8]) -> (u16, String) {
        let mut body: serde_json::Value = match parse(body) {
            Ok(b) => b,
            Err(r) => return r,
        };
        let kind = body.as_object_mut().and_then(|o| o.remove("kind"));
        let taken = |id: &str| fail(&RuntimeError::InvalidRequest(format!("job id already used: {id}")));
        match kind.as_ref().map(|k| k.as_str()) {
            None | Some(Some("onnx")) => match serde_json::from_value::<OnnxStart>(body) {
                Ok(r) if self.recon.has(&r.job_id) => taken(&r.job_id),
                Ok(r) => self.onnx.start(r, self.registry.as_ref(), self.hardware.as_ref()).await.map_or_else(|e| fail(&e), |s| ok(&s)),
                Err(e) => bad(&format!("bad JSON body: {e}")),
            },
            Some(Some("reconstruction")) => match serde_json::from_value::<ReconStart>(body) {
                Ok(r) if self.onnx.status(&r.job_id).is_ok() => taken(&r.job_id),
                Ok(r) => self.recon.start(r).await.map_or_else(|e| fail(&e), |s| ok(&s)),
                Err(e) => bad(&format!("bad JSON body: {e}")),
            },
            Some(_) => bad("`kind` must be `onnx` or `reconstruction`"),
        }
    }

    /// Starts a streamed inference and returns at once; `/v1/infer/poll` reads it.
    async fn start_job(&self, request: InferenceRequest) -> (u16, String) {
        let id = request.job_id.clone();
        let cancel = match self.jobs.reserve(&id) {
            Ok(c) => c,
            Err(e) => return fail(&e),
        };
        match self.runtime.submit_stream(request, cancel).await {
            Ok(stream) => {
                self.rt.spawn(self.jobs.clone().collect(id.clone(), stream));
                (200, json!({"job_id": id}).to_string())
            }
            Err(e) => {
                self.jobs.release(&id);
                fail(&e)
            }
        }
    }
}

/// A failed job is still a successful poll: the partial answer comes with the error.
fn poll_reply(p: &Poll) -> (u16, String) {
    let error = p.error.as_ref().map(|e| json!({"kind": error_kind(e).0, "message": e.to_string()}));
    ok(&json!({"chunks": p.chunks, "next": p.next, "done": p.done, "error": error}))
}

/// The line the binary prints once it listens (the editor reads the port from it).
#[must_use]
pub fn ready_line(port: u16) -> String {
    format!("CFA4_AI_SERVICE_READY {}", json!({"port": port}))
}
