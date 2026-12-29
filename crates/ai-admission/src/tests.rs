use std::sync::{Arc, Mutex};

use super::*;

const G: u64 = 1 << 30;

struct MockProbe(Arc<Mutex<ResourceSnapshot>>);
impl ResourceProbe for MockProbe {
    fn snapshot(&self) -> Result<ResourceSnapshot, RuntimeError> {
        Ok(*self.0.lock().unwrap())
    }
}
struct FailingProbe;
impl ResourceProbe for FailingProbe {
    fn snapshot(&self) -> Result<ResourceSnapshot, RuntimeError> {
        Err(RuntimeError::Internal("no meminfo".into()))
    }
}
struct Advice(Verdict);
impl FitAdvisor for Advice {
    fn verdict(&self, _: &str, _: ModelKind, _: &Hardware) -> Verdict {
        self.0.clone()
    }
}

fn snap() -> ResourceSnapshot {
    ResourceSnapshot { ram_total: 32 * G, ram_available: 20 * G, vram_total: Some(12 * G), vram_available: Some(10 * G), disk_available: 100 * G, cpu_cores: 8 }
}
fn no_reserve() -> Reserve {
    Reserve { ram: 0, vram: 0, disk: 0 }
}
fn ctl_with(s: ResourceSnapshot, advice: Verdict, reserve: Reserve) -> (AdmissionController, Arc<Mutex<ResourceSnapshot>>) {
    let shared = Arc::new(Mutex::new(s));
    (AdmissionController::new(Box::new(MockProbe(Arc::clone(&shared))), Box::new(Advice(advice)), reserve), shared)
}
fn ctl(s: ResourceSnapshot) -> AdmissionController {
    ctl_with(s, Verdict::Unknown, no_reserve()).0
}
fn est(ram_gib: u64) -> ResourceEstimate {
    ResourceEstimate {
        model_bytes: ram_gib * G,
        estimated_ram_bytes: Some(ram_gib * G),
        estimated_vram_bytes: Some(ram_gib * G),
        required_disk_bytes: 0,
        confidence: EstimateConfidence::Heuristic,
        warnings: vec![],
    }
}
fn req(job: &str, e: ResourceEstimate, policy: ResourcePolicy, gpu: bool) -> AdmissionRequest {
    AdmissionRequest { job_id: job.into(), model_name: "m".into(), model_kind: ModelKind::Language, estimate: e, policy, uses_gpu: gpu }
}

#[test]
fn a_model_that_fits_is_admitted_and_reserved() {
    let c = ctl(snap());
    let d = c.admit(&req("j1", est(8), ResourcePolicy::Balanced, false)).unwrap();
    assert_eq!(d.job_state(), JobState::LoadingModel);
    assert_eq!(c.reserved_jobs(), 1);
    drop(d);
    assert_eq!(c.reserved_jobs(), 0, "dropping the decision releases the reservation");
}

#[test]
fn a_second_job_cannot_take_memory_the_first_holds_and_gets_it_after_release() {
    let c = ctl(snap()); // 20 GiB available
    let first = c.admit(&req("j1", est(12), ResourcePolicy::Balanced, false)).unwrap();
    let second = c.admit(&req("j2", est(12), ResourcePolicy::Balanced, false)).unwrap();
    let Decision::Defer { shortfall, options, .. } = second else { panic!("expected Defer, got {second:?}") };
    assert_eq!(shortfall.ram, 4 * G);
    assert_eq!(options, vec![DeferOption::Queue, DeferOption::RunScheduled]);
    drop(first);
    assert!(matches!(c.admit(&req("j2", est(12), ResourcePolicy::Balanced, false)).unwrap(), Decision::Admit { .. }));
}

#[test]
fn many_jobs_never_overcommit_available_memory() {
    let c = ctl(snap()); // 20 GiB available, 3 GiB each: at most 6
    let mut held = Vec::new();
    for i in 0..50 {
        if let Decision::Admit { reservation, .. } = c.admit(&req(&format!("j{i}"), est(3), ResourcePolicy::Background, false)).unwrap() {
            held.push(reservation);
        }
    }
    assert_eq!(held.len(), 6);
}

#[test]
fn more_than_the_machine_has_is_rejected_not_deferred() {
    let d = ctl(snap()).admit(&req("j", est(64), ResourcePolicy::Balanced, false)).unwrap();
    assert_eq!(d.job_state(), JobState::BlockedByPolicy);
    assert!(matches!(d, Decision::Reject { error: RuntimeError::ResourceRejected(_), .. }));
}

#[test]
fn the_reserve_is_never_handed_out() {
    let (c, _) = ctl_with(snap(), Verdict::Unknown, Reserve { ram: 4 * G, vram: 0, disk: 0 });
    // 20 available - 4 reserve = 16 usable
    assert!(matches!(c.admit(&req("a", est(16), ResourcePolicy::Balanced, false)).unwrap(), Decision::Admit { .. }));
    assert!(matches!(c.admit(&req("b", est(17), ResourcePolicy::Balanced, false)).unwrap(), Decision::Defer { .. }));
}

#[test]
fn defer_options_follow_the_policy() {
    let mut s = snap();
    s.ram_available = G;
    let c = ctl(s);
    let opts = |p| match c.admit(&req(&format!("{p:?}"), est(4), p, false)).unwrap() {
        Decision::Defer { options, .. } => options,
        other => panic!("expected Defer, got {other:?}"),
    };
    assert_eq!(opts(ResourcePolicy::Background), vec![DeferOption::Queue]);
    assert_eq!(opts(ResourcePolicy::Scheduled), vec![DeferOption::RunScheduled]);
    assert_eq!(opts(ResourcePolicy::Interactive), vec![DeferOption::Queue, DeferOption::RunScheduled]);
}

#[test]
fn deferred_decision_warns_in_words() {
    let mut s = snap();
    s.ram_available = G;
    let Decision::Defer { warnings, .. } = ctl(s).admit(&req("j", est(4), ResourcePolicy::Interactive, false)).unwrap() else { panic!() };
    assert!(warnings.iter().any(|w| w.contains("queue the job or schedule it")));
}

#[test]
fn strict_policy_caps_are_hard() {
    let c = ctl(snap());
    let strict = ResourcePolicy::Strict { max_ram_bytes: 4 * G, max_vram_bytes: 0 };
    assert!(matches!(c.admit(&req("a", est(8), strict.clone(), false)).unwrap(), Decision::Reject { .. }));
    assert!(matches!(c.admit(&req("b", est(3), strict, false)).unwrap(), Decision::Admit { .. }));
}

#[test]
fn strict_policy_rejects_an_unknown_estimate() {
    let mut e = est(1);
    e.confidence = EstimateConfidence::Unknown;
    let strict = ResourcePolicy::Strict { max_ram_bytes: 64 * G, max_vram_bytes: 64 * G };
    assert!(matches!(ctl(snap()).admit(&req("j", e, strict, false)).unwrap(), Decision::Reject { .. }));
}

#[test]
fn unknown_estimate_falls_back_to_the_file_size_with_a_warning() {
    let mut e = est(30);
    e.confidence = EstimateConfidence::Unknown;
    e.estimated_ram_bytes = None;
    // 30 GiB file, 20 GiB free: deferred (not admitted blindly), and the warning says why.
    let Decision::Defer { warnings, shortfall, .. } = ctl(snap()).admit(&req("j", e, ResourcePolicy::Balanced, false)).unwrap() else { panic!() };
    assert_eq!(shortfall.ram, 10 * G);
    assert!(warnings.iter().any(|w| w.contains("estimate unknown")));
}

#[test]
fn gpu_job_without_a_vram_figure_is_rejected_with_a_cpu_hint() {
    let mut s = snap();
    s.vram_total = None;
    s.vram_available = None;
    let Decision::Reject { reason, .. } = ctl(s).admit(&req("j", est(4), ResourcePolicy::Balanced, true)).unwrap() else { panic!() };
    assert!(reason.contains("CPU"));
}

#[test]
fn vram_shortfall_defers_and_cpu_only_ignores_vram() {
    let mut s = snap();
    s.vram_available = Some(2 * G);
    let c = ctl(s);
    let Decision::Defer { shortfall, .. } = c.admit(&req("g", est(6), ResourcePolicy::Balanced, true)).unwrap() else { panic!() };
    assert_eq!(shortfall.vram, 4 * G);
    assert_eq!(shortfall.ram, 0);
    assert!(matches!(c.admit(&req("c", est(6), ResourcePolicy::Balanced, false)).unwrap(), Decision::Admit { .. }));
}

#[test]
fn vram_larger_than_the_card_is_rejected() {
    assert!(matches!(ctl(snap()).admit(&req("j", est(16), ResourcePolicy::Balanced, true)).unwrap(), Decision::Reject { .. }));
}

#[test]
fn disk_shortfall_defers() {
    let mut s = snap();
    s.disk_available = 2 * G;
    let mut e = est(2);
    e.required_disk_bytes = 5 * G;
    let Decision::Defer { shortfall, .. } = ctl(s).admit(&req("j", e, ResourcePolicy::Balanced, false)).unwrap() else { panic!() };
    assert_eq!(shortfall.disk, 3 * G);
}

#[test]
fn llmfit_too_tight_rejects_marginal_warns_unknown_is_ignored() {
    let fit = |f| Verdict::Fit { fit: f, mode: cfa4_ai_llmfit::Mode::CpuOnly, best_quant: "Q4".into(), est_tokens_per_s: Some(1.0), memory_required_gb: 1.0 };
    let (c, _) = ctl_with(snap(), fit(Fit::TooTight), no_reserve());
    assert!(matches!(c.admit(&req("a", est(1), ResourcePolicy::Balanced, false)).unwrap(), Decision::Reject { .. }));
    let (c, _) = ctl_with(snap(), fit(Fit::Marginal), no_reserve());
    let Decision::Admit { warnings, .. } = c.admit(&req("a", est(1), ResourcePolicy::Balanced, false)).unwrap() else { panic!() };
    assert!(warnings.iter().any(|w| w.contains("marginally")));
    for v in [Verdict::Unknown, Verdict::NotApplicable, fit(Fit::Perfect)] {
        let (c, _) = ctl_with(snap(), v, no_reserve());
        assert!(matches!(c.admit(&req("a", est(1), ResourcePolicy::Balanced, false)).unwrap(), Decision::Admit { .. }));
    }
}

#[test]
fn real_llmfit_does_not_block_a_model_it_does_not_know() {
    let c = AdmissionController::new(Box::new(MockProbe(Arc::new(Mutex::new(snap())))), Box::new(LlmfitAdvisor::new()), no_reserve());
    let mut r = req("j", est(1), ResourcePolicy::Balanced, false);
    r.model_name = "no-such-model-zzzz-9999".into();
    assert!(matches!(c.admit(&r).unwrap(), Decision::Admit { .. }));
}

#[test]
fn a_probe_failure_admits_nothing() {
    let c = AdmissionController::new(Box::new(FailingProbe), Box::new(Advice(Verdict::Unknown)), no_reserve());
    assert!(matches!(c.admit(&req("j", est(1), ResourcePolicy::Balanced, false)), Err(RuntimeError::Internal(_))));
    assert_eq!(c.reserved_jobs(), 0);
}

#[test]
fn the_same_job_cannot_reserve_twice() {
    let c = ctl(snap());
    let _held = c.admit(&req("j", est(1), ResourcePolicy::Balanced, false)).unwrap();
    assert!(matches!(c.admit(&req("j", est(1), ResourcePolicy::Balanced, false)), Err(RuntimeError::InvalidRequest(_))));
}

#[test]
fn huge_values_do_not_overflow() {
    let mut e = est(1);
    e.estimated_ram_bytes = Some(u64::MAX);
    e.required_disk_bytes = u64::MAX;
    let d = ctl(snap()).admit(&req("j", e, ResourcePolicy::Balanced, false)).unwrap();
    assert!(matches!(d, Decision::Reject { .. }));
    let mut s = snap();
    s.ram_available = u64::MAX;
    s.ram_total = u64::MAX;
    let c = ctl(s);
    let a = c.admit(&req("a", est(1), ResourcePolicy::Balanced, false)).unwrap();
    let b = c.admit(&req("b", est(1), ResourcePolicy::Balanced, false)).unwrap();
    assert!(matches!((a, b), (Decision::Admit { .. }, Decision::Admit { .. })));
}

#[test]
fn memory_freed_on_the_machine_lets_a_deferred_job_in() {
    let (c, shared) = ctl_with(snap(), Verdict::Unknown, no_reserve());
    shared.lock().unwrap().ram_available = 2 * G;
    assert!(matches!(c.admit(&req("j", est(8), ResourcePolicy::Background, false)).unwrap(), Decision::Defer { .. }));
    shared.lock().unwrap().ram_available = 20 * G;
    assert!(matches!(c.admit(&req("j", est(8), ResourcePolicy::Background, false)).unwrap(), Decision::Admit { .. }));
}

#[test]
fn meminfo_parsing() {
    let t = "MemTotal:       32768000 kB\nMemFree:  1 kB\nMemAvailable:   16384000 kB\n";
    assert_eq!(parse_meminfo(t), Some((32768000 * 1024, 16384000 * 1024)));
    assert_eq!(parse_meminfo("MemTotal: x kB\nMemAvailable: 1 kB"), None);
    assert_eq!(parse_meminfo(""), None);
    assert_eq!(parse_meminfo(&format!("MemTotal: {} kB\nMemAvailable: 1 kB", u64::MAX)), None);
}

#[test]
fn the_system_probe_measures_this_machine() {
    let s = SystemProbe::new(std::env::temp_dir()).snapshot().unwrap();
    assert!(s.ram_total > 0 && s.ram_available <= s.ram_total && s.cpu_cores >= 1);
    assert_eq!(s.vram_total, None);
}
