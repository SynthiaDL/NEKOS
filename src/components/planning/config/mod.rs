//! Runtime settings owned by planning capabilities.
pub mod file;
use super::PlanningTask;
use std::collections::BTreeMap;
pub type PlanningInstructions = BTreeMap<PlanningTask, String>;
#[derive(Debug, Clone)]
pub struct PlanningConfig {
    pub instructions: PlanningInstructions,
    pub characters: Vec<String>,
    pub input_windows: BTreeMap<PlanningTask, usize>,
}

/// Resolve task enablement from the explicitly declared planning and drama settings.
pub fn planning_enabled(
    planner: Option<&PlanningConfig>,
    drama: Option<
        &crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
    task: PlanningTask,
) -> bool {
    if planner.is_none() {
        return false;
    }
    if task == PlanningTask::Background {
        return true;
    }
    let Some(d) = drama.filter(|d| *d.enabled()) else {
        return false;
    };
    match task {
        PlanningTask::Characterizations => d.characterizations().enabled,
        PlanningTask::Coupling => d.intervention().activity_coupling.enabled,
        PlanningTask::OpeningReview | PlanningTask::OpeningRevision => {
            d.event_designer().opening_review_enabled
        }
        _ => true,
    }
}

impl PlanningConfig {
    pub fn validate(&self) -> crate::config::Result<()> {
        use strum::VariantArray;
        if self.characters.is_empty()
            || self.characters.iter().any(|c| c.trim().is_empty())
            || self
                .characters
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != self.characters.len()
        {
            return Err(crate::config::Error::InvalidConfiguration(
                "planner.characters requires unique nonempty names".into(),
            ));
        }
        for task in PlanningTask::VARIANTS
            .iter()
            .copied()
            .filter(|t| t.uses_input_window())
        {
            if self.input_windows.get(&task).is_none_or(|w| *w > 1000) {
                return Err(crate::config::Error::InvalidConfiguration(format!(
                    "missing or invalid planner.input_windows.{}",
                    task.configuration_key()
                )));
            }
        }
        Ok(())
    }
}

/// Validate the relationship between independently owned planning and drama settings.
pub fn validate_planning_pair(
    planner: Option<&PlanningConfig>,
    drama: Option<
        &crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
) -> crate::config::Result<()> {
    use crate::config::Error;
    if let Some(planner) = planner {
        planner.validate()?;
    }
    if let Some(drama) = drama {
        if !drama.enabled() {
            return Err(Error::InvalidConfiguration(
                "disabled drama must be represented by no drama configuration".into(),
            ));
        }
        let planner = planner.ok_or_else(|| {
            Error::InvalidConfiguration("drama configuration requires planner characters".into())
        })?;
        if drama.characters() != planner.characters {
            return Err(Error::InvalidConfiguration(
                "checked drama configuration belongs to a different planner character roster"
                    .into(),
            ));
        }
    }
    Ok(())
}
