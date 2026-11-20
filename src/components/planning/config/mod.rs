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
    pub relationships: super::relationship::Config,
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
    if task == PlanningTask::Relationships {
        return planner.is_some_and(|p| p.relationships.enabled);
    }
    if task == PlanningTask::InputConstraints {
        return planner.is_some_and(|p| p.relationships.enabled)
            || drama.is_some_and(|d| *d.enabled());
    }
    let Some(d) = drama.filter(|d| *d.enabled()) else {
        return false;
    };
    match task {
        PlanningTask::Characterizations => d.characterizations().enabled,
        PlanningTask::Coupling => d.intervention().activity_coupling.enabled,
        PlanningTask::Comedy => d.event_designer().facet_comedy.enabled,
        PlanningTask::ReactiveGate | PlanningTask::ReactiveComedy => {
            d.event_designer().reactive_comedy.enabled
        }
        PlanningTask::ComedyEscalation => d.event_designer().comedy_escalation.enabled,
        PlanningTask::EnvironmentGate | PlanningTask::EnvironmentDesign => {
            d.event_designer().environment.enabled
        }
        PlanningTask::WishGate | PlanningTask::WishGeneration => d.event_designer().wish.enabled,
        PlanningTask::ComedyReview | PlanningTask::ComedyRevision => {
            d.event_designer().comedy_review_enabled
                && (d.event_designer().facet_comedy.enabled
                    || d.event_designer().reactive_comedy.enabled
                    || d.event_designer().comedy_escalation.enabled)
        }
        _ => true,
    }
}

impl PlanningConfig {
    pub fn relationships(&self) -> &super::relationship::Config {
        &self.relationships
    }

    fn validate(&self) -> crate::config::Result<()> {
        use strum::VariantArray;
        if !crate::components::has_unique_trimmed_names(&self.characters) {
            return Err(crate::config::Error::InvalidConfiguration(
                "planner.characters requires unique nonempty names".into(),
            ));
        }
        self.relationships
            .validate(&self.relationships.candidates)
            .map_err(|error| crate::config::Error::InvalidConfiguration(error.to_string()))?;
        if self.relationships.groups.iter().any(|group| {
            !self.characters.contains(&group.actor) || group.actor == group.counterpart
        }) {
            return Err(crate::config::Error::InvalidConfiguration(
                "relationship group actor must belong to planner.characters and differ from counterpart"
                    .into(),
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

/// Immutable planning settings whose static contracts have been checked together.
///
/// ```compile_fail
/// use nekos::components::planning::config::CheckedPlanningConfig;
/// fn change_checked(config: &mut CheckedPlanningConfig) {
///     config.characters.clear();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct CheckedPlanningConfig {
    planning: PlanningConfig,
    drama: Option<super::drama::DramaConfig<super::drama::ConfigChecked>>,
}

impl CheckedPlanningConfig {
    pub fn new(
        planning: PlanningConfig,
        drama: Option<super::drama::DramaConfig<super::drama::ConfigChecked>>,
    ) -> crate::config::Result<Self> {
        use strum::VariantArray;
        validate_planning_pair(Some(&planning), drama.as_ref())?;
        for task in PlanningTask::VARIANTS.iter().copied().filter(|task| {
            task.uses_planner_instructions()
                && planning_enabled(Some(&planning), drama.as_ref(), *task)
        }) {
            if !planning.instructions.contains_key(&task) {
                return Err(crate::config::Error::InvalidConfiguration(format!(
                    "missing planner.instructions.{}",
                    task.configuration_key()
                )));
            }
        }
        Ok(Self { planning, drama })
    }

    /// Return editable settings; callers must check them again before execution.
    pub fn into_unchecked(
        self,
    ) -> (
        PlanningConfig,
        Option<super::drama::DramaConfig<super::drama::ConfigChecked>>,
    ) {
        (self.planning, self.drama)
    }

    pub fn planner(&self) -> &PlanningConfig {
        &self.planning
    }

    pub fn drama(&self) -> Option<&super::drama::DramaConfig<super::drama::ConfigChecked>> {
        self.drama.as_ref()
    }

    pub fn enabled(&self, task: PlanningTask) -> bool {
        planning_enabled(Some(&self.planning), self.drama.as_ref(), task)
    }
}

impl std::ops::Deref for CheckedPlanningConfig {
    type Target = PlanningConfig;

    fn deref(&self) -> &Self::Target {
        &self.planning
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded() -> PlanningConfigFileFixture {
        let (planning, drama) =
            file::PlanningConfigFile::load(std::path::Path::new("planning.toml"))
                .unwrap()
                .resolve(std::path::Path::new("."))
                .unwrap();
        (planning.unwrap(), drama)
    }

    type PlanningConfigFileFixture = (
        PlanningConfig,
        Option<super::super::drama::DramaConfig<super::super::drama::ConfigChecked>>,
    );

    #[test]
    fn checked_settings_require_every_enabled_instruction_at_the_boundary() {
        for task in [PlanningTask::Background, PlanningTask::Persona] {
            let (mut planning, drama) = loaded();
            planning.instructions.remove(&task);
            let error = CheckedPlanningConfig::new(planning, drama).unwrap_err();
            assert!(error.to_string().contains(task.configuration_key()));
        }
    }

    #[test]
    fn checked_settings_reject_a_different_drama_roster() {
        let (mut planning, drama) = loaded();
        planning.characters.reverse();
        assert!(CheckedPlanningConfig::new(planning, drama).is_err());
    }

    #[test]
    fn disabled_drama_does_not_require_its_instructions() {
        let (mut planning, _) = loaded();
        planning.relationships.enabled = false;
        planning
            .instructions
            .retain(|task, _| *task == PlanningTask::Background);
        let checked = CheckedPlanningConfig::new(planning, None).unwrap();
        assert!(checked.enabled(PlanningTask::Background));
        assert!(!checked.enabled(PlanningTask::Persona));
    }
}
