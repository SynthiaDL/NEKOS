//! Runtime settings owned by planning capabilities.
pub mod file;
use super::PlanningTask;
use crate::components::context::{
    HistoryPolicy, PrefixScope, SnapshotIsolation, StoryContext, TurnContext,
};
pub use file::PLANNING_CONFIG_VERSION;
use nekos_contracts::state::Unchecked;
use nekos_inference::LogicalContext;
use nekos_inference::types::{CallInput, CallOptions, StructuredRequest};
use std::collections::BTreeMap;
pub type PlanningInstructions = BTreeMap<PlanningTask, String>;

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WriterPolicy {
    pub character_probability: f64,
    pub plot_probability: f64,
    pub motive_probability: f64,
}
pub type WriterPolicies = BTreeMap<String, WriterPolicy>;

pub(super) fn check_policies(policies: &WriterPolicies) -> crate::config::Result<()> {
    if policies.is_empty()
        || policies.iter().any(|(model, p)| {
            model.is_empty()
                || model.trim() != model
                || [
                    p.character_probability,
                    p.plot_probability,
                    p.motive_probability,
                ]
                .iter()
                .any(|value| !(0.0..=1.0).contains(value))
        })
    {
        return Err(crate::config::Error::InvalidConfiguration(
            "planner.writer_policies requires model names with explicit probabilities in 0..=1"
                .into(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundContextConfig {
    pub history: HistoryPolicy,
    pub prefix_scope: PrefixScope,
    pub contract: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannerHistoryConfig {
    pub foreground: HistoryPolicy,
    pub persona: HistoryPolicy,
    pub relationships: HistoryPolicy,
    pub characterizations: HistoryPolicy,
    pub interaction: HistoryPolicy,
    pub events: HistoryPolicy,
    pub turn_tone: HistoryPolicy,
    pub environment_gate: HistoryPolicy,
    pub wish_gate: HistoryPolicy,
}

#[derive(Debug, Clone)]
pub struct PlanningConfigData {
    pub writer_policies: WriterPolicies,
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

/// Resolve task enablement from the explicitly declared checked planning settings.
///
/// ```compile_fail
/// use nekos::components::planning::{PlanningTask, config::{PlanningConfig, planning_enabled}};
/// fn check_unchecked(planner: &PlanningConfig) {
///     let _ = planning_enabled(Some(planner), PlanningTask::Background);
/// }
/// ```
pub fn planning_enabled(planner: Option<&CheckedPlanningConfig>, task: PlanningTask) -> bool {
    planner.is_some_and(|planner| planner.enabled(task))
}

fn planning_enabled_for(
    planner: Option<&PlanningConfigData>,
    drama: Option<
        &crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
    task: PlanningTask,
) -> bool {
    let Some(planner) = planner else {
        return false;
    };
    if matches!(task, PlanningTask::Background | PlanningTask::Foreground) {
        return true;
    }
    if task == PlanningTask::Relationships {
        return planner.relationships.enabled;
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

pub(super) fn validate_background_prefix_scope(
    prefix_scope: &PrefixScope,
) -> crate::config::Result<()> {
    if let PrefixScope::Shared(scope) = prefix_scope {
        let trimmed = scope.trim();
        if trimmed.is_empty() || trimmed != scope || scope == "none" {
            return Err(crate::config::Error::InvalidConfiguration(
                "planner.background.prefix_scope must be \"none\" or a non-empty trimmed scope name"
                    .into(),
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_logical_windows(
    persona: (usize, HistoryPolicy),
    relationships: (usize, HistoryPolicy),
    characterizations: (usize, HistoryPolicy),
) -> crate::config::Result<()> {
    for (field, window, policy) in [
        ("planner.persona.metric_window", persona.0, persona.1),
        (
            "planner.relationships.opportunity_window",
            relationships.0,
            relationships.1,
        ),
        (
            "planner.characterizations.metric_window",
            characterizations.0,
            characterizations.1,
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
        check_policies(&self.data.writer_policies)?;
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
        validate_background_prefix_scope(&self.data.background.prefix_scope)?;
        validate_logical_windows(
            (self.data.persona_metric_window, self.data.histories.persona),
            (
                self.data.relationships_opportunity_window,
                self.data.histories.relationships,
            ),
            (
                self.data.characterizations_metric_window,
                self.data.histories.characterizations,
            ),
        )?;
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
                && planning_enabled_for(Some(&planning.data), drama.as_ref(), *task)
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

    pub fn writer_policy(&self, model: &str) -> crate::config::Result<WriterPolicy> {
        self.writer_policies.get(model).copied().ok_or_else(|| {
            crate::config::Error::InvalidConfiguration(format!(
                "planner.writer_policies missing draft model {model:?}"
            ))
        })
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
        planning_enabled_for(Some(&self.data), self.state.drama.as_ref(), task)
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
            PlanningTask::Coupling => self
                .drama()
                .map(|drama| drama.intervention().activity_coupling.history),
            PlanningTask::Foreground => Some(self.data.histories.foreground),
            PlanningTask::Comedy => self
                .drama()
                .map(|drama| drama.event_designer().comedy.history),
            PlanningTask::Payoff => self
                .drama()
                .map(|drama| drama.event_designer().payoff.history),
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
mod tests;
