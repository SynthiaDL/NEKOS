//! Disposable world planning session, boundary identity and post-draw finalization.
use super::{Result, WorldPlanningUpdate, invalid};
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
            && selection.counterpart() == Some(group.counterpart.as_str())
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
    pub(super) background: crate::components::planning::config::BackgroundContextConfig,
    pub(super) histories: crate::components::planning::config::PlannerHistoryConfig,
    pub(super) persona_metric_window: usize,
    pub(super) relationships_opportunity_window: usize,
    pub(super) characterizations_metric_window: usize,
    pub(super) instructions: crate::components::planning::config::PlanningInstructions,
    pub(super) config: Option<
        &'cfg crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
    pub(super) context: std::sync::Arc<StoryContext>,
    pub(super) input: String,
    pub(super) seed_material: String,
    pub(super) relationships: &'cfg crate::components::planning::relationship::Config,
    pub(super) writer_contracts: crate::components::planning::output::WriterContracts,
    pub(super) relationship_pending: Option<RelationshipPending>,
    pub(super) relationship_finalized: bool,
    pub(super) decision: super::super::drama::RoundDecision,
    pub(super) drama_start_time: String,
    pub(super) wish_seed_trace: Option<crate::components::planning::drama::wish::WishSeedTrace>,
    pub(super) output: Option<WorldPlanningUpdate>,
}

impl<'cfg> WorldPlanningSession<'cfg> {
    pub fn new(
        mut state: PlanningState,
        settings: &'cfg crate::components::planning::config::CheckedPlanningConfig,
        context: impl Into<std::sync::Arc<StoryContext>>,
        input: String,
        seed_material: String,
    ) -> Result<Self> {
        let context = context.into();
        let planning = settings.planner();
        let config = settings.drama();
        if state.version != PlanningState::VERSION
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
            drama.expire_single_beat(context.next_turn_number());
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
            background: planning.background.clone(),
            histories: planning.histories.clone(),
            persona_metric_window: planning.persona_metric_window,
            relationships_opportunity_window: planning.relationships_opportunity_window,
            characterizations_metric_window: planning.characterizations_metric_window,
            instructions: planning
                .instructions
                .iter()
                .map(|(task, text)| {
                    let rendered = if super::requests::task_uses_characters_in_instructions(*task) {
                        super::requests::render_instructions_with_characters(
                            text,
                            &context.session.player_character,
                            &planning.characters,
                        )?
                    } else {
                        crate::components::prompt::render_player_character(
                            text,
                            &context.session.player_character,
                        )
                    };
                    Ok((*task, rendered))
                })
                .collect::<Result<_>>()?,
            config,
            context,
            input,
            seed_material,
            relationships: settings.relationships(),
            writer_contracts: settings.writer_contracts(),
            relationship_pending: None,
            relationship_finalized: false,
            decision: super::super::drama::RoundDecision::default(),
            drama_start_time,
            wish_seed_trace: None,
            output: None,
        })
    }

    pub fn merge_prewarmed_wish(
        &mut self,
        wish: crate::components::planning::drama::events::CharacterWish,
        seed_trace: Option<crate::components::planning::drama::wish::WishSeedTrace>,
    ) -> Result<()> {
        if self.output.is_some() {
            return Err(invalid(
                "cannot merge prewarmed wish after endpoint acceptance",
            ));
        }
        let config = self.drama_config()?;
        let wish_cfg = &config.event_designer().wish;
        if !wish_cfg.enabled {
            return Ok(());
        }
        let drama = self
            .state
            .drama
            .as_mut()
            .ok_or_else(|| invalid("missing drama state"))?;
        if wish.status != crate::components::planning::drama::events::WishStatus::Dormant {
            return Err(invalid("prewarmed wish must enter pool as dormant"));
        }
        if drama.creative.wishes.iter().any(|w| w.id == wish.id) {
            return Err(invalid("duplicate prewarmed wish id"));
        }
        if !drama.creative.has_wish_capacity(wish_cfg) {
            return Ok(());
        }
        drama.creative.last_wish_generation_turn = Some(wish.origin_turn);
        drama.creative.wishes.push(wish);
        self.wish_seed_trace = seed_trace;
        Ok(())
    }

    pub(crate) fn merge_prewarmed_setup(
        &mut self,
        ready: super::requests::ReadySetup,
    ) -> Result<()> {
        if !self.drama_enabled() {
            return Ok(());
        }
        let config = self.drama_config()?;
        let setups_cfg = &config.event_designer().setups;
        let turn = self.context.next_turn_number();
        let drama = self
            .state
            .drama
            .as_mut()
            .ok_or_else(|| invalid("missing drama state"))?;
        if drama
            .creative
            .last_setup_turn
            .is_some_and(|last| ready.scanned_turn <= last)
        {
            return Ok(());
        }
        if ready.hook.is_some()
            && !drama
                .creative
                .has_setup_capacity(setups_cfg, &ready.scanned_at)
        {
            drama.creative.last_setup_turn = Some(ready.scanned_turn);
            return Ok(());
        }
        drama
            .creative
            .accept_prewarmed_setup(ready.scanned_turn, &ready.scanned_at, ready.hook, turn)?;
        Ok(())
    }

    pub(in crate::components::planning) fn drama_config(
        &self,
    ) -> Result<
        &'cfg crate::components::planning::drama::DramaConfig<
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

    pub(in crate::components::planning) fn input(&self) -> &str {
        &self.input
    }

    pub(super) fn recent_turns_window(&self, window: usize) -> Vec<u64> {
        crate::components::context::recent_slice(&self.context.transcript, window)
            .iter()
            .map(|t| t.turn.turn_sequence)
            .collect()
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
            || self.state.relationships.last_advanced_turn != self.context.next_turn_number()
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

    pub fn has_pending_ordinary_draw(&self) -> bool {
        self.state
            .drama
            .as_ref()
            .is_some_and(crate::components::planning::drama::DramaState::has_pending_ordinary_draw)
    }

    pub(crate) fn pending_ordinary_slots(
        &self,
    ) -> &[crate::components::planning::drama::PendingOrdinarySlot] {
        self.state
            .drama
            .as_ref()
            .map_or(&[], |state| state.pending_ordinary_slots())
    }

    pub(crate) fn apply_creative_state(
        &mut self,
        creative: crate::components::planning::creative::CreativeUpdate,
    ) -> crate::Result<()> {
        if self.has_pending_ordinary_draw() {
            return Err(invalid(
                "pending ordinary draw must be resolved before creative design",
            ));
        }
        self.state.drama = Some(creative.into_state(self.boundary)?);
        self.decision = super::super::drama::RoundDecision::default();
        self.boundary = PlanningBoundaryId::new();
        Ok(())
    }

    /// Only allocations made at this boundary may receive a new interpretation.
    pub fn drawn_characterization_selections(
        &self,
    ) -> Vec<&crate::components::planning::drama::Selection> {
        let turn = self.context.next_turn_number();
        self.state
            .drama
            .iter()
            .flat_map(|state| state.drawn_selections(turn))
            .collect()
    }

    /// Consume checked opportunities once, after ordinary characterization assignment.
    pub fn finalize_relationship_characterization(&mut self) -> Result<()> {
        if self.has_pending_ordinary_draw() {
            return Err(invalid(
                "ordinary characterization must precede relationship finalization",
            ));
        }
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
                        && self.state.background.has_pair_in_scene(
                            &self.context.session.player_character,
                            &group.actor,
                            &group.counterpart,
                        )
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
            self.context.next_turn_number(),
            &seed,
        )?;
        self.state.relationships = next;
        self.relationship_pending = None;
        self.relationship_finalized = true;
        self.boundary = PlanningBoundaryId::new();
        Ok(())
    }

    pub fn apply_draw_characterizations(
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
        let config = self.drama_config()?;
        let state = self
            .state
            .drama
            .as_mut()
            .ok_or_else(|| invalid("missing drama state"))?;
        let (direction_id, facet_comedy) =
            state.resolve_pending_ordinary_draw(config, &verdicts)?;
        if self.decision.allow_event_design
            && self.decision.target.is_none()
            && let Some(facet_comedy) = facet_comedy
        {
            self.decision.target =
                Some(crate::components::planning::drama::CreativeTarget::Comedy {
                    direction_id,
                    facet_comedy,
                });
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
