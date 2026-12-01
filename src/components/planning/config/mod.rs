//! Runtime settings owned by planning capabilities.
pub mod file;
use super::PlanningTask;
use crate::components::context::{EphemeralBaseScope, HistorySelection, StoryContext, TurnContext};
use nekos_contracts::state::Unchecked;
use nekos_inference::LogicalContext;
use nekos_inference::types::{CallInput, CallOptions, StructuredRequest};
use std::collections::BTreeMap;
pub type PlanningInstructions = BTreeMap<PlanningTask, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundContextConfig {
    pub history_window: HistorySelection,
    pub ephemeral_base_scope: EphemeralBaseScope,
}

#[derive(Debug, Clone)]
pub struct PlanningConfigData {
    pub instructions: PlanningInstructions,
    pub characters: Vec<String>,
    pub background: BackgroundContextConfig,
    pub input_windows: BTreeMap<PlanningTask, usize>,
    pub relationships: super::relationship::Config,
}

#[derive(Debug, Clone)]
pub struct ConfigChecked {
    drama: Option<super::drama::DramaConfig<super::drama::ConfigChecked>>,
}

/// Planning settings with typestate tracking static contract validation and optional drama pairing.
///
/// ```compile_fail
/// use nekos::components::planning::config::CheckedPlanningConfig;
/// fn change_checked(config: &mut CheckedPlanningConfig) {
///     config.characters.clear();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct PlanningConfig<State = Unchecked> {
    data: PlanningConfigData,
    state: State,
}

pub type CheckedPlanningConfig = PlanningConfig<ConfigChecked>;

/// Resolve task enablement from the explicitly declared planning and drama settings.
pub fn planning_enabled<State>(
    planner: Option<&PlanningConfig<State>>,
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
        return planner.is_some_and(|p| p.data.relationships.enabled);
    }
    if task == PlanningTask::InputConstraints {
        return planner.is_some_and(|p| p.data.relationships.enabled)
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
    pub fn from_data(data: PlanningConfigData) -> Self {
        Self {
            data,
            state: Unchecked,
        }
    }

    pub fn relationships(&self) -> &super::relationship::Config {
        &self.data.relationships
    }

    fn validate(&self) -> crate::config::Result<()> {
        use strum::VariantArray;
        if !crate::components::has_unique_trimmed_names(&self.data.characters) {
            return Err(crate::config::Error::InvalidConfiguration(
                "planner.characters requires unique nonempty names".into(),
            ));
        }
        self.data
            .relationships
            .validate(&self.data.relationships.candidates)
            .map_err(|error| crate::config::Error::InvalidConfiguration(error.to_string()))?;
        if self.data.relationships.groups.iter().any(|group| {
            !self.data.characters.contains(&group.actor) || group.actor == group.counterpart
        }) {
            return Err(crate::config::Error::InvalidConfiguration(
                "relationship group actor must belong to planner.characters and differ from counterpart"
                    .into(),
            ));
        }
        if !self.data.background.history_window.is_valid() {
            return Err(crate::config::Error::InvalidConfiguration(
                "planner.background.history_window must be \"full\" or in 1..=1000".into(),
            ));
        }
        for task in PlanningTask::VARIANTS
            .iter()
            .copied()
            .filter(|t| t.uses_input_window())
        {
            if self.data.input_windows.get(&task).is_none_or(|w| *w > 1000) {
                return Err(crate::config::Error::InvalidConfiguration(format!(
                    "missing or invalid planner.input_windows.{}",
                    task.configuration_key()
                )));
            }
        }
        Ok(())
    }

    pub fn check(
        self,
        drama: Option<super::drama::DramaConfig<super::drama::ConfigChecked>>,
    ) -> crate::config::Result<CheckedPlanningConfig> {
        CheckedPlanningConfig::new(self, drama)
    }
}

impl std::ops::Deref for PlanningConfig {
    type Target = PlanningConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for PlanningConfig {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

/// Validate the relationship between independently owned planning and drama settings.
fn validate_planning_pair(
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

impl PlanningConfig<ConfigChecked> {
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
        Ok(Self {
            data: planning.data,
            state: ConfigChecked { drama },
        })
    }

    pub fn check_optional(
        planning: Option<PlanningConfig>,
        drama: Option<super::drama::DramaConfig<super::drama::ConfigChecked>>,
    ) -> crate::config::Result<Option<Self>> {
        if let Some(planning) = planning {
            Self::new(planning, drama).map(Some)
        } else {
            validate_planning_pair(None, drama.as_ref())?;
            Ok(None)
        }
    }

    /// Return editable settings; callers must check them again before execution.
    pub fn into_unchecked(
        self,
    ) -> (
        PlanningConfig,
        Option<super::drama::DramaConfig<super::drama::ConfigChecked>>,
    ) {
        (PlanningConfig::from_data(self.data), self.state.drama)
    }

    pub fn planner(&self) -> &PlanningConfigData {
        &self.data
    }

    pub fn relationships(&self) -> &super::relationship::Config {
        &self.data.relationships
    }

    pub fn drama(&self) -> Option<&super::drama::DramaConfig<super::drama::ConfigChecked>> {
        self.state.drama.as_ref()
    }

    pub fn enabled(&self, task: PlanningTask) -> bool {
        planning_enabled(Some(self), self.state.drama.as_ref(), task)
    }

    /// Build the ephemeral-base prewarm target for `background_update` when configured with a scope.
    pub(crate) fn background_base_prewarm_target(
        &self,
        context: &StoryContext,
        request_id: &str,
    ) -> crate::Result<Option<(StructuredRequest, LogicalContext)>> {
        let Some(scope) = self.data.background.ephemeral_base_scope.as_option() else {
            return Ok(None);
        };
        let instructions = super::planner::requests::render_instructions_with_characters(
            &self.data.instructions[&PlanningTask::Background],
            &context.session.player_character,
            &self.data.characters,
        )?;
        let turn = TurnContext::new(context, "", request_id, request_id);
        let logical = turn.snapshot_with_base_scope(
            PlanningTask::Background.label(),
            self.data.background.history_window,
            scope,
            CallInput::Text(String::new()),
        );
        let schema = serde_json::to_value(schemars::schema_for!(
            super::background::BackgroundUpdate
        ))?;
        let request = StructuredRequest {
            logical_context: Some(logical.clone()),
            name: PlanningTask::Background.label().into(),
            instructions,
            input: CallInput::Text(String::new()),
            schema,
            options: CallOptions::default(),
        };
        Ok(Some((request, logical)))
    }
}

impl std::ops::Deref for PlanningConfig<ConfigChecked> {
    type Target = PlanningConfigData;

    fn deref(&self) -> &Self::Target {
        &self.data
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

    #[test]
    fn background_base_prewarm_target_matches_session_background_instructions() {
        let (planning, drama) = loaded();
        let checked = CheckedPlanningConfig::new(planning, drama).unwrap();
        let context = StoryContext {
            session: nekos_contracts::persistence::Session {
                id: "prewarm-session".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: None,
                context_revision: 0,
            },
            current_time: "2026-10-20T12:00:00Z".into(),
            scene_context: "scene".into(),
            transcript: vec![],
        };
        let (prewarm, _) = checked
            .background_base_prewarm_target(&context, "req-prewarm")
            .unwrap()
            .expect("tracked planning.toml sets ephemeral_base_scope");
        let session = super::super::WorldPlanningSession::new(
            super::super::state::PlanningState::default(),
            &checked,
            context,
            "continue".into(),
            "seed".into(),
        )
        .unwrap();
        let task = session.background_task().unwrap();
        assert_eq!(prewarm.instructions, task.request.instructions);
        assert_eq!(prewarm.schema, task.request.schema);
    }
}
