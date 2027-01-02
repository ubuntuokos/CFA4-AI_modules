//! Admission of the service's GPU and RAM use through the one resource scheduler
//! (CFA4-AMPERITE-INTEGRATION-001 3.7, SZ3b): nothing starts without a reservation, and the
//! reservation is given back on every way out.

use std::sync::Arc;

use cfa4_ai_runtime_api::{DeviceProfile, ExecutionPlan, ResourceReservation, ResourceScheduler, RuntimeError};
use cfa4_tasks::budget::BudgetSettings;
use cfa4_tasks::resources::Snapshot;
use cfa4_tasks::scheduler::{PlanScheduler, SchedulerLimits};
use tokio::sync::Mutex;

/// Where a resource sample comes from.
pub type Sampler = Arc<dyn Fn() -> Snapshot + Send + Sync>;

/// The device ids and the display permission a scheduler was built with.
type Built = (Vec<String>, bool);

#[derive(Clone)]
pub struct Admission {
    sampler: Sampler,
    scheduler: Arc<Mutex<Option<(Built, PlanScheduler)>>>,
}

impl Admission {
    #[must_use]
    pub fn new(sampler: Sampler) -> Self {
        Self { sampler, scheduler: Arc::default() }
    }

    /// Takes a fresh sample and reserves what the plan needs, or refuses.
    ///
    /// # Errors
    /// When the plan does not fit now, or names a device the machine does not have.
    pub async fn reserve(&self, plan: &ExecutionPlan, profiles: &[DeviceProfile], allow_display_gpu: bool) -> Result<Lease, RuntimeError> {
        let sampler = self.sampler.clone();
        let snapshot = tokio::task::spawn_blocking(move || sampler()).await.map_err(|e| RuntimeError::Internal(format!("the resource sample failed: {e}")))?;
        let built: Built = (profiles.iter().map(|p| p.id.clone()).collect(), allow_display_gpu);
        let mut slot = self.scheduler.lock().await;
        // The devices and the permission are fixed in a scheduler: a change needs a new one,
        // which is safe only while nothing is reserved.
        let current = match slot.as_ref() {
            Some((was, scheduler)) if *was == built || scheduler.active_reservations().await > 0 => Some(scheduler.clone()),
            _ => None,
        };
        let scheduler = match current {
            Some(scheduler) => {
                scheduler.observe(snapshot).await;
                scheduler
            }
            None => {
                let mut settings = BudgetSettings::default();
                if allow_display_gpu {
                    settings.ai_gpus = snapshot.nominal.gpus.iter().filter_map(|g| Some((g.ai_key()?, true))).collect();
                }
                let limits = SchedulerLimits { max_parallel_tasks: Some(1), ..SchedulerLimits::default() };
                let scheduler = PlanScheduler::new(snapshot, settings, limits, profiles.to_vec());
                *slot = Some((built, scheduler.clone()));
                scheduler
            }
        };
        // The planner's CPU threads and pinned RAM are what the device has, not what an ONNX job
        // takes: only the memory the job needs is asked for.
        let mut demand = plan.clone();
        demand.cpu_threads = None;
        demand.pinned_ram_budget_bytes = None;
        let reservation = scheduler.reserve(&demand).await?;
        Ok(Lease { held: Some((scheduler, reservation)) })
    }

    /// Reservations held now.
    pub async fn active(&self) -> usize {
        match self.scheduler.lock().await.as_ref() {
            Some((_, scheduler)) => scheduler.active_reservations().await,
            None => 0,
        }
    }
}

/// A held reservation. [`Lease::release`] gives it back; dropping it does so too, so that a
/// panic or an aborted task leaves nothing reserved.
pub struct Lease {
    held: Option<(PlanScheduler, ResourceReservation)>,
}

impl Lease {
    pub async fn release(mut self) {
        if let Some((scheduler, reservation)) = self.held.as_ref() {
            release(scheduler, &reservation.reservation_id).await;
            self.held = None;
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        // Without a runtime the process is ending, and the ledger with it.
        if let (Some((scheduler, reservation)), Ok(runtime)) = (self.held.take(), tokio::runtime::Handle::try_current()) {
            runtime.spawn(async move { release(&scheduler, &reservation.reservation_id).await });
        }
    }
}

async fn release(scheduler: &PlanScheduler, id: &str) {
    if let Err(e) = scheduler.release(id).await {
        eprintln!("cfa4-ai-service: the reservation {id} was not released: {e}");
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use cfa4_ai_runtime_api::{DeviceKind, ExecutionMode, IoStorageStrategy, KernelSelection, TechnologyStatus, Vendor};
    use cfa4_tasks::resources::{Current, Nominal};

    const GIB: u64 = 1 << 30;

    fn machine() -> Admission {
        Admission::new(Arc::new(|| Snapshot {
            nominal: Nominal { ram_physical_bytes: Some(32 * GIB), cpus_online: Some(1), ..Nominal::default() },
            current: Current { ram_available_bytes: Some(28 * GIB), ..Current::default() },
            notes: Vec::new(),
        }))
    }

    fn plan(ram_bytes: u64) -> ExecutionPlan {
        ExecutionPlan {
            schema_version: 1,
            plan_id: "p".into(),
            plan_version: 1,
            task_id: "t".into(),
            task_type: "onnx.inference".into(),
            model_id: None,
            media_asset_ids: Vec::new(),
            backend_id: "tract-onnx".into(),
            backend_version: "1".into(),
            backend_build_id: None,
            selected_devices: vec!["cpu:0".into()],
            selected_device_roles: Vec::new(),
            display_protection_applied: false,
            execution_mode: ExecutionMode::SingleDevice,
            kernel_selection: KernelSelection { kernel: "k".into(), precision: "fp32".into(), quantization: None },
            vram_budget_bytes: None,
            vram_breakdown: None,
            ram_budget_bytes: Some(ram_bytes),
            pinned_ram_budget_bytes: Some(GIB),
            cache_policy: None,
            kv_cache_policy: None,
            cpu_threads: Some(64),
            io_storage_strategy: IoStorageStrategy::default(),
            estimated_ttft_ms: None,
            estimated_throughput: None,
            estimated_total_ms: None,
            quality_status: TechnologyStatus::Discovered,
            fallback_plan: None,
            rationale: "test".into(),
            requires_user_approval: false,
        }
    }

    fn cpu() -> Vec<DeviceProfile> {
        vec![DeviceProfile::empty("cpu:0".into(), DeviceKind::Cpu, Vendor::Unknown, "cpu".into())]
    }

    /// The device ceilings in the plan (all CPU threads, the pinned limit) do not block a job.
    #[tokio::test]
    async fn one_job_at_a_time_and_release_makes_room() {
        let admission = machine();
        let first = admission.reserve(&plan(GIB), &cpu(), false).await.unwrap();
        assert_eq!(admission.active().await, 1);
        assert!(matches!(admission.reserve(&plan(GIB), &cpu(), false).await, Err(RuntimeError::ResourceRejected(_))));
        first.release().await;
        assert_eq!(admission.active().await, 0);
        admission.reserve(&plan(GIB), &cpu(), false).await.unwrap().release().await;
    }

    #[tokio::test]
    async fn too_large_a_demand_is_refused() {
        let admission = machine();
        assert!(matches!(admission.reserve(&plan(64 * GIB), &cpu(), false).await, Err(RuntimeError::ResourceRejected(_))));
        assert_eq!(admission.active().await, 0);
    }

    #[tokio::test]
    async fn a_panic_gives_the_reservation_back() {
        let admission = machine();
        let lease = admission.reserve(&plan(GIB), &cpu(), false).await.unwrap();
        let task = tokio::spawn(async move {
            let _lease = lease;
            panic!("the run fails");
        });
        assert!(task.await.is_err());
        for _ in 0..1000 {
            if admission.active().await == 0 {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("still reserved");
    }
}
