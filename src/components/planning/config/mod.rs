//! Runtime settings owned by planning capabilities.
pub mod file;
use super::PlanningTask;
use std::collections::BTreeMap;
pub type PlanningInstructions = BTreeMap<PlanningTask, String>;
#[derive(Debug, Clone)]
pub struct PlanningConfig {
    pub instructions: PlanningInstructions,
    pub characters: Vec<String>,
}

/// Resolve task enablement from the explicitly declared planning and drama settings.
pub fn planning_active(
    planner: Option<&PlanningConfig>,
    drama: Option<&crate::domain::drama::DramaConfig<crate::domain::drama::ConfigChecked>>,
    task: PlanningTask,
) -> bool {
    if planner.is_none() {
        return false;
    }
    if task == PlanningTask::Background {
        return true;
    }
    let Some(d) = drama.filter(|d| d.enabled) else {
        return false;
    };
    match task {
        PlanningTask::Characterizations => d.characterizations.enabled,
        PlanningTask::Coupling => d.intervention.activity_coupling.enabled,
        PlanningTask::OpeningReview | PlanningTask::OpeningRevision => {
            d.event_designer.opening_review_enabled
        }
        _ => true,
    }
}
