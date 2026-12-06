//! Runtime settings owned by planning capabilities.
pub mod file;
pub use file::PLANNING_CONFIG_VERSION;
use super::PlanningTask;
use crate::components::context::{
    HistoryPolicy, PrefixScope, SnapshotIsolation, StoryContext, TurnContext,
};
use nekos_contracts::state::Unchecked;
use nekos_inference::LogicalContext;
use nekos_inference::types::{CallInput, CallOptions, StructuredRequest};
use std::collections::BTreeMap;
pub type PlanningInstructions = BTreeMap<PlanningTask, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundContextConfig {
    pub history: HistoryPolicy,
    pub prefix_scope: PrefixScope,
    pub contract: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannerHistoryConfig {
    pub persona: HistoryPolicy,
    pub relationships: HistoryPolicy,
    pub characterizations: HistoryPolicy,
    pub interaction: HistoryPolicy,
    pub events: HistoryPolicy,
    pub turn_tone: HistoryPolicy,
    pub environment_gate: HistoryPolicy,
    pub wish_gate: HistoryPolicy,
    pub input_constraints: HistoryPolicy,
}

#[derive(Debug, Clone)]
pub struct PlanningConfigData {
    pub instructions: PlanningInstructions,
    pub characters: Vec<String>,
    pub protocol_correction: String,
    pub background: BackgroundContextConfig,
    pub histories: PlannerHistoryConfig,
    pub persona_metric_window: usize,
    pub relationships_opportunity_window: usize,
    pub characterizations_metric_window: usize,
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
        PlanningTask::TurnTone => {
            d.event_designer().facet_comedy.enabled
                || d.event_designer().reactive_comedy.enabled
                || d.event_designer().environment.enabled
                || d.event_designer().wish.enabled
        }
        PlanningTask::ReactiveComedy => d.event_designer().reactive_comedy.enabled,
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
        if !crate::components::has_unique_trimmed_names(&self.data.characters) {
            return Err(crate::config::Error::InvalidConfiguration(
                "planner.characters requires unique nonempty names".into(),
            ));
        }
        if self.data.protocol_correction.trim().is_empty() {
            return Err(crate::config::Error::InvalidConfiguration(
                "planner.protocol_correction must not be empty".into(),
            ));
        }
        if self.data.background.contract.trim().is_empty() {
            return Err(crate::config::Error::InvalidConfiguration(
                "planner.background.contract must not be empty".into(),
            ));
        }
        self.data
            .relationships
            .validate(&self.data.relationships.candidates)
            .map_err(|error| crate::config::Error::InvalidConfiguration(error.to_string()))?;
        if self.data.relationships.enabled
            && self.data.relationships.groups.iter().any(|group| {
                !self.data.characters.contains(&group.actor) || group.actor == group.counterpart
            })
        {
            return Err(crate::config::Error::InvalidConfiguration(
                "relationship group actor must belong to planner.characters and differ from counterpart"
                    .into(),
            ));
        }
        if let PrefixScope::Shared(scope) = &self.data.background.prefix_scope {
            let trimmed = scope.trim();
            if trimmed.is_empty() || trimmed != scope || scope == "none" {
                return Err(crate::config::Error::InvalidConfiguration(
                    "planner.background.prefix_scope must be \"none\" or a non-empty trimmed scope name"
                        .into(),
                ));
            }
        }
        for (field, policy) in [
            ("planner.background.history", self.data.background.history),
            ("planner.persona.history", self.data.histories.persona),
            (
                "planner.relationships.history",
                self.data.histories.relationships,
            ),
            (
                "planner.characterizations.history",
                self.data.histories.characterizations,
            ),
            (
                "planner.interaction.history",
                self.data.histories.interaction,
            ),
            ("planner.events.history", self.data.histories.events),
            ("planner.turn_tone.history", self.data.histories.turn_tone),
            (
                "planner.environment_gate.history",
                self.data.histories.environment_gate,
            ),
            ("planner.wish_gate.history", self.data.histories.wish_gate),
            (
                "planner.input_constraints.history",
                self.data.histories.input_constraints,
            ),
        ] {
            if !policy.is_valid() {
                return Err(crate::config::Error::InvalidConfiguration(format!(
                    "{field} must be \"full\" or {{ compaction_limit >= 1024, retain_turns in 1..=1000 }}"
                )));
            }
        }
        for (field, window, policy) in [
            (
                "planner.persona.metric_window",
                self.data.persona_metric_window,
                self.data.histories.persona,
            ),
            (
                "planner.relationships.opportunity_window",
                self.data.relationships_opportunity_window,
                self.data.histories.relationships,
            ),
            (
                "planner.characterizations.metric_window",
                self.data.characterizations_metric_window,
                self.data.histories.characterizations,
            ),
        ] {
            if window == 0 || window > 1000 {
                return Err(crate::config::Error::InvalidConfiguration(format!(
                    "{field} must be in 1..=1000"
                )));
            }
            policy
                .check_against_logical_window(window, field)
                .map_err(crate::config::Error::InvalidConfiguration)?;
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

    pub fn task_history(&self, task: PlanningTask) -> Option<HistoryPolicy> {
        match task {
            PlanningTask::Background => Some(self.data.background.history),
            PlanningTask::Persona => Some(self.data.histories.persona),
            PlanningTask::Interaction => Some(self.data.histories.interaction),
            PlanningTask::Events => Some(self.data.histories.events),
            PlanningTask::Characterizations => Some(self.data.histories.characterizations),
            PlanningTask::Relationships => Some(self.data.histories.relationships),
            PlanningTask::TurnTone => Some(self.data.histories.turn_tone),
            PlanningTask::EnvironmentGate => Some(self.data.histories.environment_gate),
            PlanningTask::WishGate => Some(self.data.histories.wish_gate),
            PlanningTask::InputConstraints => Some(self.data.histories.input_constraints),
            PlanningTask::Coupling => self
                .drama()
                .map(|drama| drama.intervention().activity_coupling.history),
            PlanningTask::Setups => self.drama().map(|drama| drama.event_designer().setups.history),
            PlanningTask::Comedy => self.drama().map(|drama| drama.event_designer().comedy.history),
            PlanningTask::Payoff => self.drama().map(|drama| drama.event_designer().payoff.history),
            PlanningTask::ComedyReview => self
                .drama()
                .map(|drama| drama.event_designer().comedy_review.history),
            PlanningTask::ComedyRevision => self
                .drama()
                .map(|drama| drama.event_designer().comedy_revision.history),
            PlanningTask::ReactiveComedy => self
                .drama()
                .map(|drama| drama.event_designer().reactive_comedy.history),
            PlanningTask::ComedyEscalation => self
                .drama()
                .map(|drama| drama.event_designer().comedy_escalation.history),
            PlanningTask::EnvironmentDesign => self
                .drama()
                .map(|drama| drama.event_designer().environment.history),
            PlanningTask::WishGeneration => self
                .drama()
                .map(|drama| drama.event_designer().wish.history),
        }
    }

    pub fn all_task_histories(&self) -> Vec<(PlanningTask, HistoryPolicy)> {
        use strum::VariantArray;
        PlanningTask::VARIANTS
            .iter()
            .copied()
            .filter(|task| self.enabled(*task))
            .filter_map(|task| self.task_history(task).map(|history| (task, history)))
            .collect()
    }

    pub fn background_prefix_scope(&self) -> &PrefixScope {
        &self.data.background.prefix_scope
    }

    pub fn persona_metric_window(&self) -> usize {
        self.data.persona_metric_window
    }

    pub fn relationships_opportunity_window(&self) -> usize {
        self.data.relationships_opportunity_window
    }

    pub fn characterizations_metric_window(&self) -> usize {
        self.data.characterizations_metric_window
    }

    pub fn protocol_correction(&self) -> &str {
        &self.data.protocol_correction
    }

    pub fn writer_contracts(&self) -> super::output::WriterContracts {
        let drama_cfg = self.drama().filter(|d| *d.enabled());
        super::output::WriterContracts {
            drama: drama_cfg.map(|d| d.writer_contracts().clone()),
            environment: drama_cfg
                .map(|d| &d.event_designer().environment)
                .filter(|env| env.enabled)
                .map(|env| env.writer_contract.clone()),
            wish: drama_cfg
                .map(|d| &d.event_designer().wish)
                .filter(|wish| wish.enabled)
                .and_then(|wish| wish.writer_contracts.clone()),
            relationship: self
                .relationships()
                .enabled
                .then(|| self.relationships().writer_contract.clone()),
        }
    }

    /// Build the shared-prefix prewarm target for `background_update` when configured with a shared scope.
    pub(crate) fn background_base_prewarm_target(
        &self,
        context: &StoryContext,
        request_id: &str,
    ) -> crate::Result<Option<(StructuredRequest, LogicalContext)>> {
        let PrefixScope::Shared(_) = &self.data.background.prefix_scope else {
            return Ok(None);
        };
        let instructions = super::planner::requests::render_instructions_with_characters(
            &self.data.instructions[&PlanningTask::Background],
            &context.session.player_character,
            &self.data.characters,
        )?;
        let turn = TurnContext::new(context, "", request_id, request_id);
        let logical = turn.snapshot_with_prefix_scope(
            PlanningTask::Background.label(),
            self.data.background.history,
            self.data.background.prefix_scope.clone(),
            SnapshotIsolation::Strict,
            None,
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
        let (prewarm, logical) = checked
            .background_base_prewarm_target(&context, "req-prewarm")
            .unwrap()
            .expect("tracked planning.toml sets shared prefix_scope");
        let session = super::super::WorldPlanningSession::new(
            super::super::state::PlanningState::default(),
            &checked,
            context,
            "continue".into(),
            "seed".into(),
        )
        .unwrap();
        let mut task = session.background_task().unwrap();
        task.bind(session.context(), "req-prewarm", "req-prewarm")
            .unwrap();
        assert_eq!(prewarm.instructions, task.request.instructions);
        assert_eq!(prewarm.schema, task.request.schema);
        let task_logical = task.request.logical_context.as_ref().unwrap();
        assert_eq!(logical.prefix_scope, task_logical.prefix_scope);
        assert_eq!(logical.compaction, task_logical.compaction);
        assert_eq!(logical.kind, task_logical.kind);
    }

    #[test]
    fn checked_settings_validate_logical_windows_and_expose_task_histories() {
        let (planning, drama) = loaded();
        let checked = CheckedPlanningConfig::new(planning.clone(), drama.clone()).unwrap();
        assert_eq!(
            checked.background_prefix_scope(),
            &PrefixScope::Shared("background_full".into())
        );
        assert_eq!(checked.persona_metric_window(), 8);
        assert_eq!(checked.relationships_opportunity_window(), 8);
        assert_eq!(checked.characterizations_metric_window(), 8);
        let all = checked.all_task_histories();
        assert!(all.iter().any(|(t, _)| *t == PlanningTask::Background));
        assert!(all.iter().any(|(t, _)| *t == PlanningTask::TurnTone));
        assert!(!all.iter().any(|(t, _)| *t == PlanningTask::Coupling));
        assert!(all.iter().any(|(t, _)| *t == PlanningTask::WishGeneration));
        assert!(!all.iter().any(|(t, _)| *t == PlanningTask::ComedyReview));
        assert_eq!(
            checked.task_history(PlanningTask::Coupling),
            Some(HistoryPolicy::Compact {
                compaction_limit: 12000,
                retain_turns: 8
            })
        );
        assert_eq!(
            checked.task_history(PlanningTask::TurnTone),
            Some(HistoryPolicy::Compact {
                compaction_limit: 40000,
                retain_turns: 4
            })
        );

        let mut bad_window = planning.clone();
        bad_window.persona_metric_window = 0;
        assert!(CheckedPlanningConfig::new(bad_window, drama.clone()).is_err());

        let mut too_large = planning.clone();
        too_large.relationships_opportunity_window = 1001;
        assert!(CheckedPlanningConfig::new(too_large, drama.clone()).is_err());

        let mut under_retained = planning.clone();
        under_retained.histories.characterizations = HistoryPolicy::Compact {
            compaction_limit: 65000,
            retain_turns: 4,
        };
        under_retained.characterizations_metric_window = 8;
        let err = CheckedPlanningConfig::new(under_retained, drama.clone()).unwrap_err();
        assert!(err.to_string().contains("planner.characterizations.metric_window"));

        let mut bad_policy = planning.clone();
        bad_policy.histories.events = HistoryPolicy::Compact {
            compaction_limit: 512,
            retain_turns: 4,
        };
        assert!(CheckedPlanningConfig::new(bad_policy, drama.clone()).is_err());

        let mut bad_correction = planning.clone();
        bad_correction.protocol_correction = "  ".into();
        assert!(CheckedPlanningConfig::new(bad_correction, drama.clone()).is_err());

        let mut bad_bg_contract = planning;
        bad_bg_contract.background.contract = "  ".into();
        assert!(CheckedPlanningConfig::new(bad_bg_contract, drama).is_err());
    }
}
