//! The result cache of the AI jobs (J10; CFA4-AI-UTEMTERV 12.5; ADR-0008 §10 and §5; AC-20, AC-21).
//!
//! - [`CacheKey`] is the content address of one result. It extends [`JobProfile::cache_key`]
//!   (capability, implementation, **class**, seed, canonical params, model hash, input hash) with
//!   the model revision, the worker and protocol versions, the precision, the analysis scope and
//!   the media declaration, and the project the job runs for (CFA4-AGENTIC-INTELLIGENCE-001 6.4: two
//!   projects with the same input never share a result). A change in any one of them gives a new key
//!   (AC-20). A timestamp or a path is **not** a part of the key and the type has no field for one.
//! - [`CachePort`] is the `cache` schema of the store (the `AiJobStore` adapter, WP7); the crate
//!   keeps no cache of its own and links no database (D-I).
//! - [`CachingExecutor`] wraps a [`NodeExecutor`]: the same input is a hit and the worker does
//!   not run again (AC-21). A cache that fails or returns an unusable entry is a miss; the cache
//!   is only a speed-up and never fails a run.
//! - [`AnalysisScope`] says how much of the media an analysis asset covers (`frame`, `window`,
//!   `clip`, `generative`); a covered range is in [`Tick`]. The render only reads the asset.
//! - [`MediaDecl`] carries the colour space and the pixel/sample format of the input. The job spec
//!   only carries them: the conversion is the media bridge's job, and a missing declaration is
//!   refused (`AIJOB_MEDIA_DECL`), never converted silently.

use std::collections::BTreeMap;

use async_trait::async_trait;
use cfa4_pmem::ProjectUuid;
use cfa4_time::Tick;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::chain::{NodeExecutor, PlanNode, asset_ref_ok};
use crate::class::JobProfile;
use crate::error::AiJobsError;

/// Longest text in a key component or declaration.
pub const MAX_KEY_TEXT: usize = 128;

/// How much of the media an analysis asset covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// One frame (or one audio block).
    Frame,
    /// A window of time around a position.
    Window,
    /// The whole clip.
    Clip,
    /// Generated media: there is no source range.
    Generative,
}

impl Scope {
    fn tag(self) -> &'static str {
        match self {
            Self::Frame => "frame",
            Self::Window => "window",
            Self::Clip => "clip",
            Self::Generative => "generative",
        }
    }
}

/// The scope of one analysis asset and, for the scopes that read source media, the range it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalysisScope {
    /// The kind of scope.
    pub scope: Scope,
    /// The covered range `[start, end)` in ticks; required for `frame`, `window` and `clip`,
    /// absent for `generative`.
    #[serde(default)]
    pub range: Option<(Tick, Tick)>,
}

impl AnalysisScope {
    /// Refuses a scope without a range, a generative scope with one, and an empty or reversed range.
    pub fn validate(&self) -> Result<(), AiJobsError> {
        match (self.scope, self.range) {
            (Scope::Generative, None) => Ok(()),
            (Scope::Generative, Some(_)) => Err(AiJobsError::CacheKey("a generative scope has no source range".into())),
            (_, None) => Err(AiJobsError::CacheKey("the scope needs a range".into())),
            (_, Some((start, end))) if start < end => Ok(()),
            (_, Some(_)) => Err(AiJobsError::CacheKey("the range is empty or reversed".into())),
        }
    }
}

/// The colour space and the pixel or sample format the input is declared to be in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MediaDecl {
    /// The colour space (`rec709`, `srgb`, …); for audio the channel layout.
    pub color: String,
    /// The pixel or sample format (`rgb24`, `f32le`, …).
    pub format: String,
}

impl MediaDecl {
    /// Refuses an empty, too long or non-printable declaration: nothing is converted silently.
    pub fn validate(&self) -> Result<(), AiJobsError> {
        for text in [&self.color, &self.format] {
            if text.is_empty() || text.len() > MAX_KEY_TEXT || text.chars().any(char::is_control) {
                return Err(AiJobsError::MediaDecl("the colour or format is empty, too long or not printable"));
            }
        }
        Ok(())
    }
}

/// Everything beyond the [`JobProfile`] that can change a result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeyExtras {
    /// The project the job runs for (the `project_uuid` of its `.fcproj`). There is no key
    /// without a project, so one project never reads another's result.
    pub project_uuid: ProjectUuid,
    /// The model revision, from the manifest `[[weights]]` part (the hash is in the profile).
    pub model_revision: String,
    /// The worker's version.
    pub worker_version: String,
    /// The SDK protocol version the worker speaks.
    pub protocol_version: u32,
    /// The numeric precision the run uses (`fp16`, `fp32`, …).
    pub precision: String,
    /// The analysis scope.
    pub scope: AnalysisScope,
    /// The declared media format; `None` for a capability without media input (text).
    #[serde(default)]
    pub media: Option<MediaDecl>,
}

/// The content address of one result: 64 lowercase hex characters.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CacheKey(String);

impl CacheKey {
    /// The key as text (the `cache` row's key).
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Makes the key of `profile` run with `extras`. The profile, the scope and the media
    /// declaration are validated first. A change in any component gives a new key (AC-20).
    pub fn compute(profile: &JobProfile, extras: &KeyExtras) -> Result<Self, AiJobsError> {
        let base = profile.cache_key().map_err(|e| AiJobsError::CacheKey(e.to_string()))?;
        extras.scope.validate()?;
        if let Some(media) = &extras.media {
            media.validate()?;
        }
        for (name, text) in [("model revision", &extras.model_revision), ("worker version", &extras.worker_version), ("precision", &extras.precision)] {
            if text.is_empty() || text.len() > MAX_KEY_TEXT || text.chars().any(char::is_control) {
                return Err(AiJobsError::CacheKey(format!("the {name} is empty, too long or not printable")));
            }
        }
        let (start, end) = extras.scope.range.map_or(("none".to_owned(), "none".to_owned()), |(s, e)| (s.0.to_string(), e.0.to_string()));
        let (color, format) = extras.media.as_ref().map_or(("none", "none"), |m| (m.color.as_str(), m.format.as_str()));
        let protocol = extras.protocol_version.to_string();
        let mut hash = Sha256::new();
        for part in [
            "cfa4-ai-cache-v3",
            extras.project_uuid.as_str(),
            base.as_str(),
            extras.model_revision.as_str(),
            extras.worker_version.as_str(),
            protocol.as_str(),
            extras.precision.as_str(),
            extras.scope.scope.tag(),
            start.as_str(),
            end.as_str(),
            color,
            format,
        ] {
            hash.update((part.len() as u64).to_be_bytes());
            hash.update(part.as_bytes());
        }
        Ok(Self(hash.finalize().iter().map(|b| format!("{b:02x}")).collect()))
    }
}

/// One cached result: the asset the engine stored, and the scope it covers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CacheEntry {
    /// The asset reference the node produced.
    pub asset: String,
    /// The scope the asset covers.
    pub scope: AnalysisScope,
}

/// The `cache` schema of the store (the `AiJobStore` adapter binds it, WP7).
#[async_trait]
pub trait CachePort: Send + Sync {
    /// The entry under `key`, if any.
    async fn lookup(&self, key: &CacheKey) -> Result<Option<CacheEntry>, AiJobsError>;
    /// Keeps `entry` under `key`.
    async fn store(&self, key: &CacheKey, entry: &CacheEntry) -> Result<(), AiJobsError>;
}

/// Makes the cache key and the scope of one plan node; the engine knows the profile, the model
/// revision and the media declaration of every node.
pub trait NodeKeyer: Send + Sync {
    /// The key and scope of `node`, given the asset references it reads.
    fn key(&self, node: &PlanNode, inputs: &BTreeMap<String, String>) -> Result<(CacheKey, AnalysisScope), AiJobsError>;
}

/// A [`NodeExecutor`] that asks the cache first (AC-21).
pub struct CachingExecutor<'a> {
    inner: &'a dyn NodeExecutor,
    cache: &'a dyn CachePort,
    keyer: &'a dyn NodeKeyer,
}

impl<'a> CachingExecutor<'a> {
    /// Wraps `inner` with `cache`; `keyer` makes the key of each node.
    pub fn new(inner: &'a dyn NodeExecutor, cache: &'a dyn CachePort, keyer: &'a dyn NodeKeyer) -> Self {
        Self { inner, cache, keyer }
    }
}

#[async_trait]
impl NodeExecutor for CachingExecutor<'_> {
    async fn run(&self, node: &PlanNode, inputs: &BTreeMap<String, String>) -> Result<String, AiJobsError> {
        // a node that cannot be keyed is refused: running it uncached would hide the bad spec
        let (key, scope) = self.keyer.key(node, inputs)?;
        if let Ok(Some(entry)) = self.cache.lookup(&key).await
            && entry.scope == scope
            && asset_ref_ok(&entry.asset)
        {
            return Ok(entry.asset);
        }
        let asset = self.inner.run(node, inputs).await?;
        if asset_ref_ok(&asset) {
            // the cache is a speed-up: a failed store does not fail the run
            let _ = self.cache.store(&key, &CacheEntry { asset: asset.clone(), scope }).await;
        }
        Ok(asset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    use crate::chain::ChainStage;
    use crate::class::JobClass;

    fn profile() -> JobProfile {
        JobProfile {
            capability: "audio.align.en".into(),
            implementation: "wav2vec2-onnx".into(),
            class: JobClass::Final,
            seed: 7,
            params: serde_json::json!({"a": 1, "b": [1, 2]}),
            model_sha256: "a".repeat(64),
            input_sha256: "b".repeat(64),
            ram_bytes: 1 << 30,
            cpu_milli: 1000,
            vram_bytes: Some(1 << 30),
            vendor: None,
        }
    }

    fn project(n: u32) -> ProjectUuid {
        ProjectUuid::parse(&format!("0197a2b4-1c2d-7abc-8def-{n:012x}")).unwrap()
    }

    fn extras() -> KeyExtras {
        KeyExtras {
            project_uuid: project(1),
            model_revision: "rev-1".into(),
            worker_version: "0.1.0".into(),
            protocol_version: 5,
            precision: "fp16".into(),
            scope: AnalysisScope { scope: Scope::Clip, range: Some((Tick(0), Tick(1000))) },
            media: Some(MediaDecl { color: "rec709".into(), format: "rgb24".into() }),
        }
    }

    fn key(profile: &JobProfile, extras: &KeyExtras) -> String {
        CacheKey::compute(profile, extras).unwrap().as_str().to_owned()
    }

    // AC-20: any key component changes the key; a timestamp or a path is not a component.
    #[test]
    fn every_key_component_changes_the_key() {
        let base = key(&profile(), &extras());
        assert_eq!(base, key(&profile(), &extras()));
        assert_eq!(base.len(), 64);
        let mut changed = Vec::new();
        let mut p = profile();
        p.capability = "audio.align.hu".into();
        changed.push(key(&p, &extras()));
        let mut p = profile();
        p.class = JobClass::Preview;
        changed.push(key(&p, &extras()));
        let mut p = profile();
        p.seed = 8;
        changed.push(key(&p, &extras()));
        let mut p = profile();
        p.params = serde_json::json!({"a": 2, "b": [1, 2]});
        changed.push(key(&p, &extras()));
        let mut p = profile();
        p.model_sha256 = "c".repeat(64);
        changed.push(key(&p, &extras()));
        let mut p = profile();
        p.input_sha256 = "c".repeat(64);
        changed.push(key(&p, &extras()));
        let mut e = extras();
        e.project_uuid = project(2);
        changed.push(key(&profile(), &e));
        let mut e = extras();
        e.model_revision = "rev-2".into();
        changed.push(key(&profile(), &e));
        let mut e = extras();
        e.worker_version = "0.2.0".into();
        changed.push(key(&profile(), &e));
        let mut e = extras();
        e.protocol_version = 6;
        changed.push(key(&profile(), &e));
        let mut e = extras();
        e.precision = "fp32".into();
        changed.push(key(&profile(), &e));
        let mut e = extras();
        e.scope = AnalysisScope { scope: Scope::Window, range: Some((Tick(0), Tick(1000))) };
        changed.push(key(&profile(), &e));
        let mut e = extras();
        e.scope.range = Some((Tick(0), Tick(1001)));
        changed.push(key(&profile(), &e));
        let mut e = extras();
        e.media = Some(MediaDecl { color: "srgb".into(), format: "rgb24".into() });
        changed.push(key(&profile(), &e));
        let mut e = extras();
        e.media = Some(MediaDecl { color: "rec709".into(), format: "rgba".into() });
        changed.push(key(&profile(), &e));
        let mut e = extras();
        e.media = None;
        changed.push(key(&profile(), &e));
        for (i, k) in changed.iter().enumerate() {
            assert_ne!(k, &base, "component {i}");
        }
        let mut all: Vec<&String> = changed.iter().collect();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), changed.len(), "two different changes shared a key");
    }

    #[test]
    fn params_key_order_does_not_change_the_key() {
        let mut p = profile();
        p.params = serde_json::json!({"b": [1, 2], "a": 1});
        assert_eq!(key(&p, &extras()), key(&profile(), &extras()));
    }

    #[test]
    fn bad_scopes_declarations_and_texts_are_refused() {
        let mut e = extras();
        e.scope.range = None;
        assert_eq!(CacheKey::compute(&profile(), &e).unwrap_err().code(), "AIJOB_CACHE_KEY");
        let mut e = extras();
        e.scope.range = Some((Tick(5), Tick(5)));
        assert_eq!(CacheKey::compute(&profile(), &e).unwrap_err().code(), "AIJOB_CACHE_KEY");
        let mut e = extras();
        e.scope = AnalysisScope { scope: Scope::Generative, range: Some((Tick(0), Tick(1))) };
        assert_eq!(CacheKey::compute(&profile(), &e).unwrap_err().code(), "AIJOB_CACHE_KEY");
        let mut e = extras();
        e.scope = AnalysisScope { scope: Scope::Generative, range: None };
        assert!(CacheKey::compute(&profile(), &e).is_ok());
        let mut e = extras();
        e.media = Some(MediaDecl { color: String::new(), format: "rgb24".into() });
        assert_eq!(CacheKey::compute(&profile(), &e).unwrap_err().code(), "AIJOB_MEDIA_DECL");
        let mut e = extras();
        e.media = Some(MediaDecl { color: "rec709".into(), format: "a\nb".into() });
        assert_eq!(CacheKey::compute(&profile(), &e).unwrap_err().code(), "AIJOB_MEDIA_DECL");
        let mut e = extras();
        e.precision = String::new();
        assert_eq!(CacheKey::compute(&profile(), &e).unwrap_err().code(), "AIJOB_CACHE_KEY");
        let mut p = profile();
        p.model_sha256 = "zz".into();
        assert_eq!(CacheKey::compute(&p, &extras()).unwrap_err().code(), "AIJOB_CACHE_KEY");
    }

    #[test]
    fn extras_reject_unknown_fields() {
        let text = r#"{"projectUuid":"0197a2b4-1c2d-7abc-8def-000000000001","modelRevision":"r","workerVersion":"1","protocolVersion":5,"precision":"fp16","scope":{"scope":"generative"},"path":"/tmp/x"}"#;
        assert!(serde_json::from_str::<KeyExtras>(text).is_err());
        let ok = r#"{"projectUuid":"0197a2b4-1c2d-7abc-8def-000000000001","modelRevision":"r","workerVersion":"1","protocolVersion":5,"precision":"fp16","scope":{"scope":"generative"}}"#;
        assert!(serde_json::from_str::<KeyExtras>(ok).is_ok());
    }

    #[derive(Default)]
    struct Memory {
        entries: Mutex<BTreeMap<String, CacheEntry>>,
        fail: bool,
    }

    #[async_trait]
    impl CachePort for Memory {
        async fn lookup(&self, key: &CacheKey) -> Result<Option<CacheEntry>, AiJobsError> {
            if self.fail {
                return Err(AiJobsError::Audit("db down".into()));
            }
            Ok(self.entries.lock().unwrap().get(key.as_str()).cloned())
        }
        async fn store(&self, key: &CacheKey, entry: &CacheEntry) -> Result<(), AiJobsError> {
            if self.fail {
                return Err(AiJobsError::Audit("db down".into()));
            }
            self.entries.lock().unwrap().insert(key.as_str().to_owned(), entry.clone());
            Ok(())
        }
    }

    #[derive(Default)]
    struct Worker {
        runs: AtomicU32,
        asset: &'static str,
    }

    #[async_trait]
    impl NodeExecutor for Worker {
        async fn run(&self, node: &PlanNode, _inputs: &BTreeMap<String, String>) -> Result<String, AiJobsError> {
            self.runs.fetch_add(1, Ordering::SeqCst);
            Ok(if self.asset.is_empty() { format!("asset:{}", node.id) } else { self.asset.to_owned() })
        }
    }

    struct Keyer {
        extras: KeyExtras,
        input_sha: Mutex<String>,
    }

    impl NodeKeyer for Keyer {
        fn key(&self, _node: &PlanNode, _inputs: &BTreeMap<String, String>) -> Result<(CacheKey, AnalysisScope), AiJobsError> {
            let mut p = profile();
            p.input_sha256 = self.input_sha.lock().unwrap().clone();
            Ok((CacheKey::compute(&p, &self.extras)?, self.extras.scope))
        }
    }

    fn node() -> PlanNode {
        PlanNode { id: "a".into(), capability: "audio.align.en".into(), stage: ChainStage::Analysis, depends_on: vec![], chunk: None }
    }

    fn keyer() -> Keyer {
        Keyer { extras: extras(), input_sha: Mutex::new("b".repeat(64)) }
    }

    // AC-21: the same input is a hit, and the worker does not run again.
    #[tokio::test]
    async fn the_same_input_is_a_hit_and_the_worker_does_not_run_again() {
        let (worker, cache, keyer) = (Worker::default(), Memory::default(), keyer());
        let exec = CachingExecutor::new(&worker, &cache, &keyer);
        let first = exec.run(&node(), &BTreeMap::new()).await.unwrap();
        let second = exec.run(&node(), &BTreeMap::new()).await.unwrap();
        assert_eq!(first, second);
        assert_eq!(worker.runs.load(Ordering::SeqCst), 1);
        *keyer.input_sha.lock().unwrap() = "c".repeat(64);
        exec.run(&node(), &BTreeMap::new()).await.unwrap();
        assert_eq!(worker.runs.load(Ordering::SeqCst), 2, "a changed input is a miss");
    }

    // CFA4-AGENTIC-INTELLIGENCE-001 10.1 test 6: the same input in another project is a miss.
    #[tokio::test]
    async fn another_projects_result_is_never_a_hit() {
        let (worker, cache, first) = (Worker::default(), Memory::default(), keyer());
        let mut second = keyer();
        second.extras.project_uuid = project(2);
        CachingExecutor::new(&worker, &cache, &first).run(&node(), &BTreeMap::new()).await.unwrap();
        CachingExecutor::new(&worker, &cache, &second).run(&node(), &BTreeMap::new()).await.unwrap();
        assert_eq!(worker.runs.load(Ordering::SeqCst), 2);
        assert_eq!(cache.entries.lock().unwrap().len(), 2);
        // a key without a project, or with a false one, cannot be read at all
        for text in [
            r#"{"modelRevision":"r","workerVersion":"1","protocolVersion":5,"precision":"fp16","scope":{"scope":"generative"}}"#,
            r#"{"projectUuid":"","modelRevision":"r","workerVersion":"1","protocolVersion":5,"precision":"fp16","scope":{"scope":"generative"}}"#,
        ] {
            assert!(serde_json::from_str::<KeyExtras>(text).is_err());
        }
    }

    #[tokio::test]
    async fn a_failing_cache_is_a_miss_and_never_fails_the_run() {
        let (worker, cache, keyer) = (Worker::default(), Memory { fail: true, ..Memory::default() }, keyer());
        let exec = CachingExecutor::new(&worker, &cache, &keyer);
        assert!(exec.run(&node(), &BTreeMap::new()).await.is_ok());
        assert!(exec.run(&node(), &BTreeMap::new()).await.is_ok());
        assert_eq!(worker.runs.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn an_unusable_entry_is_a_miss_and_a_bad_asset_is_not_stored() {
        let (worker, cache, keyer) = (Worker::default(), Memory::default(), keyer());
        let (k, scope) = keyer.key(&node(), &BTreeMap::new()).unwrap();
        cache.entries.lock().unwrap().insert(k.as_str().to_owned(), CacheEntry { asset: "bad\nref".into(), scope });
        let exec = CachingExecutor::new(&worker, &cache, &keyer);
        assert_eq!(exec.run(&node(), &BTreeMap::new()).await.unwrap(), "asset:a");
        assert_eq!(worker.runs.load(Ordering::SeqCst), 1);
        let bad_worker = Worker { asset: "bad\nref", ..Worker::default() };
        let empty = Memory::default();
        let exec = CachingExecutor::new(&bad_worker, &empty, &keyer);
        exec.run(&node(), &BTreeMap::new()).await.unwrap();
        assert!(empty.entries.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_node_that_cannot_be_keyed_is_refused_without_running() {
        let mut bad = keyer();
        bad.extras.media = Some(MediaDecl { color: String::new(), format: String::new() });
        let (worker, cache) = (Worker::default(), Memory::default());
        let exec = CachingExecutor::new(&worker, &cache, &bad);
        assert_eq!(exec.run(&node(), &BTreeMap::new()).await.unwrap_err().code(), "AIJOB_MEDIA_DECL");
        assert_eq!(worker.runs.load(Ordering::SeqCst), 0);
    }
}
