//! Maps runtime [`cfa4_ai_runtime_api::JobState`] onto the existing `cfa4-ai-jobs` `JobPhase` names (U3).

use cfa4_ai_runtime_api::JobState;

/// Snake_case `JobPhase` name. No new state vocabulary.
pub fn job_state_to_phase_name(state: JobState) -> &'static str {
    match state {
        JobState::Created | JobState::Validating | JobState::Queued => "pending",
        JobState::ResourceAdmission | JobState::WaitingForResources | JobState::BlockedByPolicy => "preparing_model",
        JobState::LoadingModel => "loading",
        JobState::Running | JobState::Streaming => "running",
        JobState::Finalizing => "finishing",
        JobState::Completed => "succeeded",
        JobState::Failed | JobState::RuntimeFault | JobState::Recovering => "failed",
        JobState::Cancelling | JobState::Cancelled => "cancelled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_covers_every_job_state() {
        let all = [
            JobState::Created,
            JobState::Validating,
            JobState::Queued,
            JobState::ResourceAdmission,
            JobState::WaitingForResources,
            JobState::BlockedByPolicy,
            JobState::LoadingModel,
            JobState::Running,
            JobState::Streaming,
            JobState::Cancelling,
            JobState::RuntimeFault,
            JobState::Recovering,
            JobState::Finalizing,
            JobState::Completed,
            JobState::Cancelled,
            JobState::Failed,
        ];
        for s in all {
            let name = job_state_to_phase_name(s);
            assert!(
                matches!(name, "pending" | "preparing_model" | "loading" | "running" | "finishing" | "succeeded" | "failed" | "cancelled"),
                "{s:?} -> {name}"
            );
        }
        assert_eq!(job_state_to_phase_name(JobState::Running), "running");
        assert_eq!(job_state_to_phase_name(JobState::Completed), "succeeded");
    }
}
