// SPDX-License-Identifier: GPL-3.0-or-later
//! What a step's run profile asks of the one scheduler (W2 of the plan). Nothing here reserves
//! anything: it only builds the request the queue of `cfa4-tasks` decides on.

use cfa4_route::Vendor;
use cfa4_tasks::{Class, GpuRequest, Priority, Request, StartMode, UtcMs};
use cfa4_workforce::{FallbackProfile, StartPolicy, StepProfile};

use crate::TaskPlan;

fn priority(name: &str) -> Result<Priority, &'static str> {
    match name {
        "low" => Ok(Priority::Low),
        "normal" => Ok(Priority::Normal),
        "high" => Ok(Priority::High),
        _ => Err("unknown priority in the run profile"),
    }
}

fn class(name: &str) -> Result<Class, &'static str> {
    match name {
        "interactive" => Ok(Class::Interactive),
        "background" => Ok(Class::Background),
        "speculative" => Ok(Class::Speculative),
        "final_render" => Ok(Class::FinalRender),
        _ => Err("unknown resource class in the run profile"),
    }
}

/// The names of the profile that only a fixed set of values may take.
pub(crate) fn check(profile: &StepProfile) -> Result<(), &'static str> {
    profile.priority.as_deref().map(priority).transpose()?;
    profile.resource_class.as_deref().map(class).transpose()?;
    Ok(())
}

/// The installation's plan of a step with the run profile laid over it. `gpu_preference` is a
/// vendor (`nvidia`, `amd`, `intel`) or a render node; `io_class` is kept with the run only, the
/// queue has no storage budget to bind it to.
pub(crate) fn requested(mut base: TaskPlan, profile: Option<&StepProfile>) -> Result<TaskPlan, &'static str> {
    let Some(profile) = profile else { return Ok(base) };
    check(profile)?;
    if let Some(name) = &profile.priority {
        base.priority = priority(name)?;
    }
    if let Some(name) = &profile.resource_class {
        base.request.class = class(name)?;
    }
    if profile.cpu_milli > 0 {
        base.request.cpu_milli = profile.cpu_milli;
    }
    if profile.ram_bytes > 0 {
        base.request.ram_bytes = profile.ram_bytes;
    }
    let vram = if profile.vram_recommended_bytes > 0 { profile.vram_recommended_bytes } else { profile.vram_min_bytes };
    if vram > 0 {
        let gpu = base.request.gpu.get_or_insert(GpuRequest { vram_bytes: vram, node: None, vendor: None, exclusive: false });
        gpu.vram_bytes = vram;
    }
    if let Some(gpu) = &mut base.request.gpu {
        match profile.gpu_preference.as_deref() {
            Some("nvidia") => gpu.vendor = Some(Vendor::Nvidia),
            Some("amd") => gpu.vendor = Some(Vendor::Amd),
            Some("intel") => gpu.vendor = Some(Vendor::Intel),
            Some(node) => gpu.node = Some(node.to_owned()),
            None => {}
        }
        gpu.exclusive |= profile.gpu_exclusive;
    }
    Ok(base)
}

/// A fallback that gives another result needs a person (plan 6).
pub(crate) fn changes_result(fallback: &FallbackProfile) -> bool {
    fallback.changes_result || fallback.precision.is_some()
}

/// The request of the fallback profile; `None` when it asks for the CPU and the operation may not
/// run there, or when it changes nothing.
pub(crate) fn fallback_request(primary: &Request, fallback: &FallbackProfile, cpu_allowed: bool) -> Option<Request> {
    let mut request = primary.clone();
    if fallback.cpu_only {
        if !cpu_allowed {
            return None;
        }
        request.gpu = None;
    } else if fallback.vram_min_bytes > 0 {
        request.gpu.as_mut()?.vram_bytes = fallback.vram_min_bytes;
    }
    (request != *primary || fallback.precision.is_some()).then_some(request)
}

/// What to try next for a task that never fits as it was asked: first the same work at the least
/// VRAM it declares, then the fallback when it may be used without a person.
pub(crate) fn next_request(current: &Request, primary: &Request, profile: &StepProfile, cpu_allowed: bool) -> Option<(Request, bool)> {
    let mut ladder = vec![(primary.clone(), false)];
    if let Some(gpu) = &primary.gpu
        && profile.vram_min_bytes > 0
        && profile.vram_min_bytes < gpu.vram_bytes
    {
        let mut least = primary.clone();
        least.gpu = Some(GpuRequest { vram_bytes: profile.vram_min_bytes, ..gpu.clone() });
        ladder.push((least, false));
    }
    if let Some(fallback) = profile.fallback.as_ref().filter(|f| !changes_result(f))
        && let Some(request) = fallback_request(primary, fallback, cpu_allowed)
    {
        ladder.push((request, true));
    }
    let at = ladder.iter().position(|(request, _)| request == current)?;
    ladder.into_iter().nth(at.saturating_add(1))
}

/// When the step's task may start; `not_before` is the delay of a retry.
pub(crate) fn start_mode(profile: Option<&StepProfile>, not_before: Option<UtcMs>) -> StartMode {
    let (start, at) = match profile.map(|p| &p.start) {
        Some(StartPolicy::Now) => (StartMode::Now, None),
        Some(StartPolicy::At { at }) => {
            let at = chrono::DateTime::parse_from_rfc3339(at).ok().and_then(|t| u64::try_from(t.timestamp_millis()).ok()).unwrap_or(0);
            (StartMode::At { at }, Some(at))
        }
        Some(StartPolicy::WhenResources) | None => (StartMode::WhenResources, None),
    };
    match not_before {
        Some(delay) => StartMode::AtWithResources { at: at.map_or(delay, |at| at.max(delay)) },
        None => start,
    }
}
