//! CPU inference rule per operation class (CFA4-MODEL-RUNTIME-MANAGER-001 MR-04, AC-08; D4).
//!
//! The rule is data, one flag per operation class (`ai.task_class_policy`: `allowed` /
//! `prohibited`): CPU inference follows the class's flag. A GPU-bound class never falls back to
//! the CPU silently: without an eligible accelerator the job is queued or rejected with a stated
//! reason. The audio class keeps the documented exception: the audio path already has a supported
//! CPU worker, so its runtime configuration keeps `allow_cpu_fallback: true`
//! ([`crate::audio_runtime_config`]). The text class (the local llama.cpp worker) also allows the
//! CPU. The translation class (CFA4-HUNGARIAN-TRANSLATION-ENGINE-001, J2) allows the CPU too; its
//! machine floor is 16 GB RAM with no GPU requirement (`cfa4_tasks::translation_floor`). Unknown classes are prohibited: no silent fallback.
//!
//! Pure: no storage, no process, no network.

use cfa4_ai_runtime_api::{BackendKind, DeviceDescriptor, InferenceRuntime, InferenceTask};
use serde::{Deserialize, Serialize};

use crate::error::AiJobsError;

/// The operation classes of the CPU inference rule (D4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationClass {
    /// Audio work: speech synthesis, recognition, VAD, alignment, voice design, sound effects.
    Audio,
    /// Text work: generation, chat, embedding, structured extraction (the local llama.cpp worker).
    Text,
    /// Machine translation (CFA4-HUNGARIAN-TRANSLATION-ENGINE-001, J2): its own class, CPU allowed.
    Translation,
    /// Image and video understanding.
    Vision,
    /// Image generation.
    ImageGeneration,
    /// Video generation.
    VideoGeneration,
    /// Any other capability: treated as GPU-bound (prohibited), so no silent fallback happens.
    Other,
}

impl OperationClass {
    /// Stable id, the `task_class` value of `ai.task_class_policy`.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Text => "text",
            Self::Translation => "translation",
            Self::Vision => "vision",
            Self::ImageGeneration => "image_generation",
            Self::VideoGeneration => "video_generation",
            Self::Other => "other",
        }
    }

    /// The operation class of a runtime task. Unknown custom capabilities fall in [`Self::Other`].
    #[must_use]
    pub fn of_task(task: &InferenceTask) -> Self {
        match task {
            InferenceTask::AudioTranscription
            | InferenceTask::AudioGeneration
            | InferenceTask::AudioTts
            | InferenceTask::AudioVad
            | InferenceTask::AudioAlign
            | InferenceTask::VoiceDesign
            | InferenceTask::AudioSfxGen => Self::Audio,
            InferenceTask::TextGeneration | InferenceTask::ChatCompletion | InferenceTask::Embedding | InferenceTask::StructuredExtraction => Self::Text,
            InferenceTask::ImageUnderstanding | InferenceTask::VideoUnderstanding => Self::Vision,
            InferenceTask::Custom { capability } => {
                let c = capability.to_ascii_lowercase();
                if c == "translation" || c.starts_with("translation.") {
                    Self::Translation
                } else if c.starts_with("audio") || matches!(c.as_str(), "tts" | "asr" | "vad" | "align" | "voice_design" | "sfx_gen") {
                    Self::Audio
                } else if c.starts_with("image_gen") {
                    Self::ImageGeneration
                } else if c.starts_with("video_gen") {
                    Self::VideoGeneration
                } else {
                    Self::Other
                }
            }
        }
    }
}

/// The CPU inference flag of one operation class (the `ai.task_class_policy.cpu_inference` value).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuInference {
    Allowed,
    Prohibited,
}

impl CpuInference {
    /// Stable id: `allowed` or `prohibited`.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Prohibited => "prohibited",
        }
    }
}

/// The per-class CPU inference flags. An unlisted class is prohibited: no silent fallback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskClassPolicy {
    rules: Vec<(OperationClass, CpuInference)>,
}

impl Default for TaskClassPolicy {
    fn default() -> Self {
        Self::default_policy()
    }
}

impl TaskClassPolicy {
    /// The rule of D4 (2026-12-25):
    /// - `audio`: allowed — the documented exception; the audio path has a supported CPU worker
    ///   and keeps `allow_cpu_fallback: true`.
    /// - `text`: allowed — the local llama.cpp worker runs on the CPU (needs AVX2).
    /// - `translation`: allowed — the CPU translation worker (int8) is the validated path (J2,
    ///   2026-12-29); machine floor 16 GB RAM, no GPU requirement.
    /// - `vision`, `image_generation`, `video_generation`, `other`: prohibited — GPU-bound classes.
    #[must_use]
    pub fn default_policy() -> Self {
        Self {
            rules: vec![
                (OperationClass::Audio, CpuInference::Allowed),
                (OperationClass::Text, CpuInference::Allowed),
                (OperationClass::Translation, CpuInference::Allowed),
                (OperationClass::Vision, CpuInference::Prohibited),
                (OperationClass::ImageGeneration, CpuInference::Prohibited),
                (OperationClass::VideoGeneration, CpuInference::Prohibited),
                (OperationClass::Other, CpuInference::Prohibited),
            ],
        }
    }

    /// Builds a policy from rows (`ai.task_class_policy` rows). A class may appear once; a duplicate
    /// row is refused.
    pub fn from_rows(rows: &[(OperationClass, CpuInference)]) -> Result<Self, &'static str> {
        let mut policy = Self { rules: Vec::new() };
        for (class, rule) in rows {
            if policy.rules.iter().any(|(c, _)| c == class) {
                return Err("duplicate task class row");
            }
            policy.rules.push((*class, *rule));
        }
        Ok(policy)
    }

    /// Sets one class's flag (replacing the earlier one).
    pub fn set(&mut self, class: OperationClass, rule: CpuInference) {
        if let Some(entry) = self.rules.iter_mut().find(|(c, _)| *c == class) {
            entry.1 = rule;
        } else {
            self.rules.push((class, rule));
        }
    }

    /// The CPU inference flag of `class`. An unlisted class is prohibited.
    #[must_use]
    pub fn cpu_inference(&self, class: OperationClass) -> CpuInference {
        self.rules.iter().find(|(c, _)| *c == class).map_or(CpuInference::Prohibited, |(_, r)| *r)
    }

    /// Whether the class allows the CPU (the value `allow_cpu_fallback` carries for the class).
    #[must_use]
    pub fn cpu_allowed(&self, class: OperationClass) -> bool {
        self.cpu_inference(class) == CpuInference::Allowed
    }

    /// The `allow_cpu_fallback` value a runtime configuration uses for `class`'s jobs: `true` for
    /// an allowed class (the audio exception among them), `false` for a GPU-bound class.
    #[must_use]
    pub fn allow_cpu_fallback(&self, class: OperationClass) -> bool {
        self.cpu_allowed(class)
    }

    /// The device decision for one task, given the devices the runtime reports.
    ///
    /// - An available, eligible accelerator (any backend other than the CPU) is used.
    /// - Otherwise an allowed class runs on the CPU; the audio class is marked as the D4 exception.
    /// - Otherwise the class is GPU-bound: with `queue_allowed` (background work) the job waits in
    ///   the queue for an accelerator; without it the job is rejected. The reason names the class.
    #[must_use]
    pub fn decide(&self, task: &InferenceTask, devices: &[DeviceDescriptor], queue_allowed: bool) -> CpuDecision {
        let class = OperationClass::of_task(task);
        if devices.iter().any(|d| d.is_available && d.backend != BackendKind::Cpu) {
            return CpuDecision::Accelerator;
        }
        if self.cpu_allowed(class) {
            return CpuDecision::Cpu { exception: class == OperationClass::Audio };
        }
        let reason = format!("the `{}` operation class is GPU-bound: no eligible accelerator is available and CPU inference is prohibited", class.id());
        if queue_allowed { CpuDecision::Queue { reason } } else { CpuDecision::Reject { reason } }
    }

    /// Gates one task against the devices the runtime reports (AC-08). `enumerate_devices` is asked
    /// from the runtime on every call; the runtime is never started or submitted by this method.
    ///
    /// - [`CpuDecision::Queue`] → [`Admission::Queued`] (the job waits, nothing runs),
    /// - [`CpuDecision::Reject`] → [`AiJobsError::CpuProhibited`] (`AIJOB_CPU_PROHIBITED`),
    /// - accelerator or CPU → [`Admission::Run`] with the decision (the caller submits on that device).
    pub async fn admit(&self, runtime: &dyn InferenceRuntime, task: &InferenceTask, queue_allowed: bool) -> Result<Admission, AiJobsError> {
        let devices = runtime.enumerate_devices().await.map_err(|e| AiJobsError::Runtime(e.to_string()))?;
        match self.decide(task, &devices, queue_allowed) {
            CpuDecision::Queue { reason } => Ok(Admission::Queued { reason }),
            CpuDecision::Reject { reason } => Err(AiJobsError::CpuProhibited(reason)),
            decision @ (CpuDecision::Accelerator | CpuDecision::Cpu { .. }) => Ok(Admission::Run { decision }),
        }
    }
}

/// The result of the CPU-policy gate for one task (AC-08).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admission {
    /// The task may run now; `decision` says on which device (accelerator or CPU).
    Run { decision: CpuDecision },
    /// GPU-bound class without an eligible accelerator: the job stays in the queue with `reason`.
    Queued { reason: String },
}

/// What the host does for one task's device (AC-08). Nothing changes silently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CpuDecision {
    /// An available, eligible accelerator is used.
    Accelerator,
    /// CPU is used. `exception` is true for the audio class (the D4 exception, `allow_cpu_fallback: true`).
    Cpu { exception: bool },
    /// GPU-bound class without an eligible accelerator: the queue waits for one (reason stated).
    Queue { reason: String },
    /// GPU-bound class without an eligible accelerator: the job is rejected (reason stated).
    Reject { reason: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cpu_device() -> DeviceDescriptor {
        DeviceDescriptor {
            id: "cpu0".into(),
            backend: BackendKind::Cpu,
            name: "cpu".into(),
            vendor: None,
            total_memory_bytes: None,
            available_memory_bytes: None,
            is_available: true,
            capability_tags: Vec::new(),
        }
    }

    fn cuda_device() -> DeviceDescriptor {
        DeviceDescriptor {
            id: "gpu0".into(),
            backend: BackendKind::Cuda,
            name: "gpu".into(),
            vendor: None,
            total_memory_bytes: Some(16 << 30),
            available_memory_bytes: Some(12 << 30),
            is_available: true,
            capability_tags: Vec::new(),
        }
    }

    #[test]
    fn default_policy_flags_follow_d4() {
        let p = TaskClassPolicy::default_policy();
        assert_eq!(p.cpu_inference(OperationClass::Audio), CpuInference::Allowed);
        assert_eq!(p.cpu_inference(OperationClass::Text), CpuInference::Allowed);
        assert_eq!(p.cpu_inference(OperationClass::Translation), CpuInference::Allowed);
        for class in [OperationClass::Vision, OperationClass::ImageGeneration, OperationClass::VideoGeneration, OperationClass::Other] {
            assert_eq!(p.cpu_inference(class), CpuInference::Prohibited, "{}", class.id());
        }
        // unlisted class in a custom policy: prohibited
        let empty = TaskClassPolicy::from_rows(&[]).expect("empty policy");
        assert_eq!(empty.cpu_inference(OperationClass::Text), CpuInference::Prohibited);
        let mut rows = vec![(OperationClass::VideoGeneration, CpuInference::Prohibited)];
        assert!(TaskClassPolicy::from_rows(&rows).is_ok());
        rows.push((OperationClass::VideoGeneration, CpuInference::Allowed));
        assert!(TaskClassPolicy::from_rows(&rows).is_err());
        let mut p2 = p.clone();
        p2.set(OperationClass::Vision, CpuInference::Allowed);
        assert!(p2.cpu_allowed(OperationClass::Vision));
    }

    #[test]
    fn tasks_map_to_their_operation_class() {
        assert_eq!(OperationClass::of_task(&InferenceTask::AudioTts), OperationClass::Audio);
        assert_eq!(OperationClass::of_task(&InferenceTask::AudioTranscription), OperationClass::Audio);
        assert_eq!(OperationClass::of_task(&InferenceTask::ChatCompletion), OperationClass::Text);
        assert_eq!(OperationClass::of_task(&InferenceTask::TextGeneration), OperationClass::Text);
        assert_eq!(OperationClass::of_task(&InferenceTask::ImageUnderstanding), OperationClass::Vision);
        assert_eq!(OperationClass::of_task(&InferenceTask::VideoUnderstanding), OperationClass::Vision);
        assert_eq!(OperationClass::of_task(&InferenceTask::Custom { capability: "image_gen".into() }), OperationClass::ImageGeneration);
        assert_eq!(OperationClass::of_task(&InferenceTask::Custom { capability: "video_gen.svd".into() }), OperationClass::VideoGeneration);
        assert_eq!(OperationClass::of_task(&InferenceTask::Custom { capability: "tts".into() }), OperationClass::Audio);
        assert_eq!(OperationClass::of_task(&InferenceTask::Custom { capability: "mystery".into() }), OperationClass::Other);
        assert_eq!(OperationClass::of_task(&InferenceTask::Custom { capability: "translation".into() }), OperationClass::Translation);
        assert_eq!(OperationClass::of_task(&InferenceTask::Custom { capability: "Translation.hu".into() }), OperationClass::Translation);
        // not a prefix match on the bare word: an unrelated capability stays `other`
        assert_eq!(OperationClass::of_task(&InferenceTask::Custom { capability: "translational_drift".into() }), OperationClass::Other);
    }

    #[test]
    fn translation_runs_on_the_cpu_and_a_prohibited_class_refuses_it() {
        let p = TaskClassPolicy::default_policy();
        let task = InferenceTask::Custom { capability: "translation".into() };
        // CPU only: the translation class runs (no exception flag: that is audio's)
        assert_eq!(p.decide(&task, &[cpu_device()], false), CpuDecision::Cpu { exception: false });
        // with an accelerator it still prefers it
        assert_eq!(p.decide(&task, &[cpu_device(), cuda_device()], false), CpuDecision::Accelerator);
        assert!(p.allow_cpu_fallback(OperationClass::Translation));
        // the class is its own flag: prohibiting it refuses the job with the class named (AC-14)
        let mut strict = p.clone();
        strict.set(OperationClass::Translation, CpuInference::Prohibited);
        match strict.decide(&task, &[cpu_device()], false) {
            CpuDecision::Reject { reason } => assert!(reason.contains("`translation`"), "{reason}"),
            other => panic!("expected reject, got {other:?}"),
        }
        // before J2 the same capability fell in `other`: it must not any more
        assert_ne!(OperationClass::of_task(&task), OperationClass::Other);
    }

    #[test]
    fn a_gpu_bound_class_queues_or_rejects_without_an_accelerator() {
        let p = TaskClassPolicy::default_policy();
        let cpu = [cpu_device()];
        let video = InferenceTask::Custom { capability: "video_gen".into() };
        match p.decide(&video, &cpu, true) {
            CpuDecision::Queue { reason } => assert!(reason.contains("video_generation") && reason.contains("GPU-bound"), "{reason}"),
            other => panic!("expected queue, got {other:?}"),
        }
        match p.decide(&video, &cpu, false) {
            CpuDecision::Reject { reason } => assert!(reason.contains("prohibited"), "{reason}"),
            other => panic!("expected reject, got {other:?}"),
        }
        // with an eligible accelerator the same class runs on it; a CPU-only device list does not count
        assert_eq!(p.decide(&video, &[cpu_device(), cuda_device()], false), CpuDecision::Accelerator);
    }

    #[tokio::test]
    async fn admit_gates_against_the_runtime_devices() {
        use cfa4_ai_runtime_api::mock::{MockRuntime, StreamScript};
        let rt = MockRuntime::new(StreamScript::Complete);
        // MockRuntime is CPU-only: an accelerator is never eligible.
        let rt: Box<dyn InferenceRuntime> = Box::new(rt);
        let p = TaskClassPolicy::default_policy();
        assert!(matches!(p.admit(&*rt, &InferenceTask::AudioTts, false).await, Ok(Admission::Run { decision: CpuDecision::Cpu { exception: true } })));
        let video = InferenceTask::Custom { capability: "video_gen".into() };
        match p.admit(&*rt, &video, true).await {
            Ok(Admission::Queued { reason }) => assert!(reason.contains("video_generation"), "{reason}"),
            other => panic!("expected queued, got {other:?}"),
        }
        match p.admit(&*rt, &video, false).await {
            Err(e) => assert_eq!(e.code(), "AIJOB_CPU_PROHIBITED"),
            other => panic!("expected refusal, got {other:?}"),
        }
    }

    #[test]
    fn audio_keeps_the_cpu_exception_and_text_allows_the_cpu() {
        let p = TaskClassPolicy::default_policy();
        let cpu = [cpu_device()];
        assert_eq!(p.decide(&InferenceTask::AudioTts, &cpu, false), CpuDecision::Cpu { exception: true });
        assert_eq!(p.decide(&InferenceTask::ChatCompletion, &cpu, false), CpuDecision::Cpu { exception: false });
        // the runtime configuration flag follows the class
        assert!(p.allow_cpu_fallback(OperationClass::Audio));
        assert!(!p.allow_cpu_fallback(OperationClass::VideoGeneration));
        assert!(!p.allow_cpu_fallback(OperationClass::ImageGeneration));
    }
}
