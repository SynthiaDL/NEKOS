//! Disposable world planning session, boundary identity and post-draw finalization.
use super::{PlanningTask, Result, WorldPlanningUpdate, invalid};
use crate::components::context::StoryContext;
use crate::components::error::Error as ComponentError;
use crate::components::planning::identity::PlanningBoundaryId;
use crate::components::planning::state::PlanningState;
use crate::components::turns::time::timestamp;

pub(super) struct RelationshipPending {
    pub(super) origin: PlanningBoundaryId,
    pub(super) input: RelationshipInputReady,
}

pub(super) struct RelationshipInputReady {
    pub(super) opportunities: Vec<crate::components::planning::relationship::Opportunity>,
    pub(super) block_new_reason: Option<String>,
}

fn ordinary_relationship_group_is_assigned(
    group: &crate::components::planning::relationship::Group,
    selections: &[&crate::components::planning::drama::Selection],
) -> bool {
    selections.iter().any(|selection| {
        selection.actor == group.actor
            && selection.realization.counterpart() == Some(&group.counterpart)
            && selection
                .characterization
                .as_ref()
                .is_some_and(|chosen| group.candidate_ids.contains(&chosen.id))
    })
}

pub struct WorldPlanningSession<'cfg> {
    pub(super) state: PlanningState,
    pub(super) boundary: PlanningBoundaryId,
    pub(super) characters: Vec<String>,
    pub(super) input_windows: std::collections::BTreeMap<PlanningTask, usize>,
    pub(super) instructions: crate::components::planning::config::PlanningInstructions,
    pub(super) config: Option<
        &'cfg crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
    pub(super) context: StoryContext,
    pub(super) input: String,
    pub(super) seed_material: String,
    pub(super) characterization_seed: Option<String>,
    pub(super) relationships: &'cfg crate::components::planning::relationship::Config,
    pub(super) relationship_pending: Option<RelationshipPending>,
    pub(super) relationship_finalized: bool,
    pub(super) decision: super::super::drama::RoundDecision,
    pub(super) drama_start_time: String,
    pub(super) output: Option<WorldPlanningUpdate>,
}

impl<'cfg> WorldPlanningSession<'cfg> {
    pub fn new(
        mut state: PlanningState,
        settings: &'cfg crate::components::planning::config::CheckedPlanningConfig,
        context: StoryContext,
        input: String,
        seed_material: String,
    ) -> Result<Self> {
        let planning = settings.planner();
        let config = settings.drama();
        if state.version != 20
            || state
                .through_time
                .as_ref()
                .map(|t| timestamp(t))
                .transpose()?
                .is_some_and(|t| timestamp(&context.current_time).is_ok_and(|now| t > now))
        {
            return Err(ComponentError::IncompatiblePlanningState.into());
        }
        timestamp(&context.current_time)?;
        if config.is_some() && state.drama.is_none() {
            return Err(ComponentError::IncompatiblePlanningState.into());
        }
        if let Some(drama) = &mut state.drama {
            drama.expire_single_beat(context.transcript.len() + 1);
            drama.activity_coupling = None;
        }
        let drama_start_time = state
            .through_time
            .clone()
            .unwrap_or_else(|| context.current_time.clone());
        Ok(Self {
            state,
            boundary: PlanningBoundaryId::new(),
            characters: planning.characters.clone(),
            input_windows: planning.input_windows.clone(),
            instructions: planning
                .instructions
                .iter()
                .map(|(task, text)| {
                    (
                        *task,
                        crate::components::prompt::render_player_character(
                            text,
                            &context.session.player_character,
                        ),
                    )
                })
                .collect(),
            config,
            context,
            input,
            seed_material,
            characterization_seed: None,
            relationships: settings.relationships(),
            relationship_pending: None,
            relationship_finalized: false,
            decision: super::super::drama::RoundDecision::default(),
            drama_start_time,
            output: None,
        })
    }

    pub(in crate::components::planning) fn drama_config(
        &self,
    ) -> Result<
        &crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    > {
        self.config.ok_or_else(|| invalid("drama is disabled"))
    }

    pub(in crate::components::planning) fn boundary_id(&self) -> PlanningBoundaryId {
        self.boundary
    }

    pub fn state(&self) -> &PlanningState {
        &self.state
    }

    pub(super) fn characters(&self) -> &[String] {
        &self.characters
    }

    pub(in crate::components::planning) fn input(&self) -> &str {
        &self.input
    }

    pub(super) fn input_window(&self, task: PlanningTask) -> usize {
        self.input_windows[&task]
    }

    pub(super) fn drama_enabled(&self) -> bool {
        self.config.is_some()
    }

    /// Diagnostic serialization does not expose the mutable state representation to workflow.
    pub(crate) fn draw_diagnostic(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.state.drama)?)
    }

    /// A current-turn policy trace for workflow diagnostics; it never drives scheduling.
    pub fn relationship_diagnostic(&self) -> Result<Option<serde_json::Value>> {
        if !self.relationships.enabled
            || !self.relationship_finalized
            || self.state.relationships.last_advanced_turn != self.context.transcript.len() + 1
        {
            return Ok(None);
        }
        self.state
            .relationships
            .trace
            .as_ref()
            .map(serde_json::to_value)
            .transpose()
            .map_err(Into::into)
    }

    pub fn context(&self) -> &StoryContext {
        &self.context
    }

    pub(crate) fn apply_creative_state(
        &mut self,
        creative: crate::components::planning::creative::CreativeUpdate,
    ) -> crate::Result<()> {
        self.state.drama = Some(creative.into_state(self.boundary)?);
        self.decision = super::super::drama::RoundDecision::default();
        self.boundary = PlanningBoundaryId::new();
        Ok(())
    }

    /// Only allocations made at this boundary may receive a new interpretation.
    pub fn drawn_characterization_selections(
        &self,
    ) -> Vec<&crate::components::planning::drama::Selection> {
        let turn = self.context.transcript.len() + 1;
        self.state
            .drama
            .iter()
            .flat_map(|state| {
                state
                    .directions
                    .iter()
                    .chain(state.pending_allocation.iter().map(|p| &p.direction))
            })
            .filter(|d| d.core.created_turn == turn)
            .flat_map(|d| &d.core.selections)
            .collect()
    }

    /// Consume checked opportunities once, after ordinary characterization assignment.
    pub fn finalize_relationship_characterization(&mut self) -> Result<()> {
        if !self.relationships.enabled {
            return Ok(());
        }
        let pending = self
            .relationship_pending
            .as_ref()
            .ok_or_else(|| invalid("relationship recognition has not been accepted"))?;
        if pending.origin != self.boundary {
            return Err(invalid(
                "relationship recognition belongs to an obsolete planning boundary",
            ));
        }
        let prohibited = pending.input.block_new_reason.is_some();
        let jumped = self
            .output
            .as_ref()
            .ok_or_else(|| invalid("planning endpoint has not been accepted"))?
            .background
            .advances_time_from(&self.context.current_time)?;
        let ordinary = self.drawn_characterization_selections();
        let opportunities: Vec<_> = pending
            .input
            .opportunities
            .iter()
            .filter(|opportunity| {
                if prohibited || jumped {
                    return false;
                }
                self.relationships.groups.iter().any(|group| {
                    group.id == opportunity.group_id
                        && self.state.background.foreground.contains(&group.actor)
                        && (group.counterpart == self.context.session.player_character
                            || self
                                .state
                                .background
                                .foreground
                                .contains(&group.counterpart))
                        && !ordinary_relationship_group_is_assigned(group, &ordinary)
                })
            })
            .cloned()
            .collect();
        let seed = crate::components::planning::drama::projection::sampling_seed(
            &format!("{}:relationship-characterizations", self.seed_material),
            self.context.session.last_turn_id.as_deref(),
            &self.input,
        )?;
        let mut next = self.state.relationships.clone();
        next.advance(
            self.relationships,
            &self.relationships.candidates,
            &opportunities,
            self.context.transcript.len() + 1,
            &seed,
        )?;
        self.state.relationships = next;
        self.relationship_pending = None;
        self.relationship_finalized = true;
        self.boundary = PlanningBoundaryId::new();
        Ok(())
    }

    pub(crate) fn apply_draw_characterizations(
        &mut self,
        verdicts: crate::components::planning::recognition::DrawVerdicts<
            crate::components::planning::recognition::DrawChecked,
        >,
    ) -> Result<()> {
        if self.relationships.enabled && self.relationship_finalized {
            return Err(invalid(
                "ordinary characterization must precede relationship finalization",
            ));
        }
        if self
            .relationship_pending
            .as_ref()
            .is_some_and(|pending| pending.origin != self.boundary)
        {
            return Err(invalid(
                "relationship recognition belongs to an obsolete planning boundary",
            ));
        }
        let verdicts = verdicts.into_values_for(self.boundary)?.characterizations;
        let config = self.config.ok_or_else(|| invalid("drama is disabled"))?;
        let turn = self.context.transcript.len() + 1;
        let seed = self
            .characterization_seed
            .as_deref()
            .ok_or_else(|| invalid("characterization assignment requires an accepted draw"))?;
        let state = self
            .state
            .drama
            .as_mut()
            .ok_or_else(|| invalid("missing drama state"))?;
        let mut traces = Vec::new();
        for direction in state
            .directions
            .iter_mut()
            .chain(
                state
                    .pending_allocation
                    .iter_mut()
                    .map(|p| &mut p.direction),
            )
            .filter(|d| d.core.created_turn == turn)
        {
            let assigned =
                config
                    .characterizations()
                    .assign(&mut direction.core.selections, &verdicts, seed);
            traces.extend(assigned);
        }
        let realizations: Vec<_> = state
            .directions
            .iter()
            .chain(state.pending_allocation.iter().map(|p| &p.direction))
            .filter(|d| d.core.created_turn == turn)
            .flat_map(|d| &d.core.selections)
            .collect();
        let realizations = serde_json::to_value(realizations)?;
        if let Some(trace) = &mut state.last_trace {
            trace["characterizations"] = serde_json::json!(traces);
            if trace.get("realizations").is_some() {
                trace["realizations"] = serde_json::json!(realizations);
            }
        }
        self.boundary = PlanningBoundaryId::new();
        if let Some(pending) = &mut self.relationship_pending {
            pending.origin = self.boundary;
        }
        Ok(())
    }

    pub(super) fn characterization_candidates(
        &self,
    ) -> Vec<&crate::components::planning::characterization::Candidate> {
        let Some(config) = self.config else {
            return vec![];
        };
        config.characterizations().offered(
            &self.state.background.foreground,
            &self.context.session.player_character,
        )
    }

    pub fn world_inputs(&self) -> Result<crate::components::planning::output::WorldInputs> {
        let output = self
            .output
            .as_ref()
            .ok_or_else(|| invalid("planner has not finished"))?;
        Ok(
            crate::components::planning::output::WorldInputs::from_background(
                output.background.clone(),
            ),
        )
    }

    pub fn visible_changes(
        &self,
    ) -> Option<&[crate::components::planning::background::Perceptible]> {
        self.output
            .as_ref()
            .map(|o| o.background.visible.as_slice())
    }
}

#[cfg(test)]
#[path = "relationship_tests.rs"]
mod relationship_tests;
