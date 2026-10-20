//! Parallel v16 background authorship and committed narrative recognition.
use crate::domain::Error as DomainError;
use crate::storage::Error as StorageError;
use crate::{
    Error, Result,
    components::planning::tasks::{
        EventsResult, InteractionResult, MetricsResult, PersonaResult, PlanningRequest,
        PlanningTask, RecognitionResult,
    },
    domain::{
        background::BackgroundOutput,
        turns::ContextDraft,
        world::{WorldState, timestamp},
    },
    inference::types::StructuredRequest,
};
mod assembly;
pub(crate) mod requests;

fn invalid(message: &str) -> Error {
    DomainError::InvalidModelOutput(format!("background planner: {message}")).into()
}

fn validate_direction_events(
    status: &crate::domain::drama::Status,
    events: &[&crate::domain::drama::events::ActualEvent],
) -> Result<()> {
    use crate::domain::drama::{Status, events::EventStatus};
    // Activity state is independent of outstanding requests. Pausing releases
    // creative emphasis without closing the event or withdrawing its requests.
    let live = |event: &&crate::domain::drama::events::ActualEvent| {
        matches!(event.status, EventStatus::Active | EventStatus::Waiting)
    };
    let valid = match status {
        Status::Active => events.iter().any(live),
        Status::Paused => {
            events
                .iter()
                .any(|event| event.status == EventStatus::Paused)
                && !events.iter().any(live)
        }
        Status::Waiting => events.iter().any(|event| {
            event.status == EventStatus::Waiting
                && !event.unresolved.is_empty()
                && event
                    .player_dependency
                    .as_ref()
                    .is_some_and(|s| !s.trim().is_empty())
        }),
        _ => true,
    };
    if !valid {
        return Err(invalid(
            "direction status must match related activity; paused cannot have live events, and waiting needs a player dependency",
        ));
    }
    Ok(())
}

#[derive(Clone)]
pub struct BackgroundPlanner {
    pub state: WorldState,
    config: crate::domain::drama::ValidatedDramaConfig,
    characters: Vec<String>,
    context: ContextDraft,
    input: String,
    seed_material: String,
    characterization_seed: Option<String>,
    drama_start_time: String,
    output: Option<BackgroundOutput>,
}
impl BackgroundPlanner {
    pub fn new(
        mut state: WorldState,
        config: crate::domain::drama::ValidatedDramaConfig,
        context: ContextDraft,
        input: String,
        seed_material: String,
    ) -> Result<Self> {
        let characters = config.characters().to_vec();
        if state.version != 16
            || state
                .through_time
                .as_ref()
                .map(|t| timestamp(t))
                .transpose()?
                .is_some_and(|t| timestamp(&context.current_time).is_ok_and(|now| t > now))
        {
            return Err(DomainError::IncompatibleWorldState.into());
        }
        timestamp(&context.current_time)?;
        if config.enabled && state.drama.is_none() {
            return Err(DomainError::IncompatibleWorldState.into());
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
            config,
            characters,
            context,
            input,
            seed_material,
            characterization_seed: None,
            drama_start_time,
            output: None,
        })
    }
    /// Only allocations made at this boundary may receive a new interpretation.
    pub fn drawn_characterization_selections(&self) -> Vec<&crate::domain::drama::Selection> {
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
            .filter(|d| d.episode.created_turn == turn)
            .flat_map(|d| &d.episode.selections)
            .collect()
    }

    pub fn apply_draw_characterizations(&mut self, verdicts: &[String]) -> Result<()> {
        let selections = self.drawn_characterization_selections();
        let offered: Vec<_> = self
            .config
            .characterizations
            .candidates
            .iter()
            .filter(|c| {
                self.config.characterizations.enabled
                    && c.weight > 0
                    && selections.iter().any(|s| {
                        s.actor == c.actor
                            && s.facet.id == c.facet_id
                            && s.realization.counterpart.as_deref() == Some(c.counterpart.as_str())
                    })
            })
            .collect();
        self.config
            .characterizations
            .validate_verdicts(&offered, verdicts)?;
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
            .filter(|d| d.episode.created_turn == turn)
        {
            let assigned = self.config.characterizations.assign(
                &mut direction.episode.selections,
                verdicts,
                seed,
            );
            traces.extend(assigned);
        }
        let realizations: Vec<_> = state
            .directions
            .iter()
            .chain(state.pending_allocation.iter().map(|p| &p.direction))
            .filter(|d| d.episode.created_turn == turn)
            .flat_map(|d| &d.episode.selections)
            .cloned()
            .collect();
        if let Some(trace) = &mut state.last_trace {
            trace["characterizations"] = serde_json::json!(traces);
            if trace.get("realizations").is_some() {
                trace["realizations"] = serde_json::json!(realizations);
            }
        }
        Ok(())
    }

    fn characterization_candidates(&self) -> Vec<&crate::domain::characterization::Candidate> {
        if !self.config.enabled {
            return vec![];
        }
        self.config.characterizations.offered(
            &self.state.background.foreground,
            &self.context.session.player_character,
        )
    }

    pub fn accept(&mut self, value: &BackgroundOutput) -> Result<()> {
        if self.output.is_some() {
            return Err(invalid("endpoint already accepted"));
        }
        let mut next = self.clone();
        next.apply(value)?;
        *self = next;
        Ok(())
    }
    #[allow(clippy::too_many_lines)]
    fn apply(&mut self, value: &BackgroundOutput) -> Result<()> {
        let c = &self.config;
        let v = &c.intervention;
        let next = self.state.background.apply(
            &value.background,
            &self.characters,
            &self.context.session.player_character,
            &self.context.current_time,
        )?;
        if c.enabled {
            let a = value
                .drama
                .as_ref()
                .ok_or_else(|| invalid("missing independent drama assessment"))?;
            c.characterizations
                .validate_verdicts(&self.characterization_candidates(), &a.characterizations)?;
            // Recognition ran concurrently against committed facts. Final endpoint
            // membership is enforced locally, never inferred from the other call.
            let mut assessment = a.clone();
            for e in &mut assessment.eligibility {
                e.present = value.background.foreground.contains(&e.actor);
                e.available &= e.present;
            }
            let a = &mut assessment;
            if a.reviews.iter().flat_map(|r| &r.evidence).any(|e| {
                e.turn.is_some_and(|n| {
                    !self
                        .context
                        .transcript
                        .iter()
                        .any(|t| t.turn.turn_sequence == n as u64)
                })
            }) {
                return Err(invalid("drama evidence outside committed branch"));
            }
            let window = self.metric_window(v.window);
            let turns: Vec<_> = window
                .iter()
                .map(|t| {
                    usize::try_from(t.turn).map_err(|_| {
                        StorageError::InvalidStoredDocument(
                            "turn sequence exceeds platform index range".into(),
                        )
                    })
                })
                .collect::<std::result::Result<_, StorageError>>()?;
            let committed: Vec<_> = self
                .context
                .transcript
                .iter()
                .map(|t| {
                    Ok((
                        usize::try_from(t.turn.turn_sequence).map_err(|_| {
                            StorageError::InvalidStoredDocument(
                                "turn sequence exceeds platform index range".into(),
                            )
                        })?,
                        t.narrative.clone(),
                    ))
                })
                .collect::<std::result::Result<_, StorageError>>()?;
            let validate_citation = |citation: &crate::domain::drama::events::Citation| {
                if !committed.iter().any(|(turn, _)| *turn == citation.turn) {
                    return Err(invalid("active facet evidence needs a committed turn"));
                }
                Ok(())
            };
            if let Some(metrics) = &a.metrics {
                for citation in metrics.actors.iter().flat_map(|m| &m.evidence) {
                    if !turns.contains(&citation.turn) {
                        return Err(invalid(
                            "metric evidence must reference a committed turn in metric_window",
                        ));
                    }
                }
            }
            for citation in a
                .eligibility
                .iter()
                .flat_map(|e| &e.active_facets)
                .flat_map(|f| &f.evidence)
            {
                validate_citation(citation)?;
            }
            let seed = crate::domain::drama::projection::sampling_seed(
                v.sampling_seed.as_deref().unwrap_or(&self.seed_material),
                self.context.session.last_turn_id.as_deref(),
                &self.input,
            )?;
            self.characterization_seed = Some(seed.clone());
            let state = self
                .state
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state; use :new"))?;
            let mut topology_characters = self.characters.clone();
            topology_characters.push(self.context.session.player_character.clone());
            state
                .topology
                .refresh(&a.topology_turns, &committed, &topology_characters)?;
            // A turn begins when the previous one ended; the first turn's start is unknown.
            let transcript = &self.context.transcript;
            state.topology.stamp(&|turn| {
                transcript
                    .iter()
                    .find(|t| t.turn.turn_sequence.checked_add(1) == u64::try_from(turn).ok())
                    .map(|t| t.turn.end_time.clone())
            });
            let latest = committed.last().map_or(0, |(turn, _)| *turn);
            for request in &a.pending_requests {
                request.validate(&self.characters, latest)?;
            }
            state.refresh_appearances(
                c,
                &value.appearances,
                &committed,
                &self.context.session.player_character,
            )?;
            let mut all_characters = self.characters.clone();
            all_characters.push(self.context.session.player_character.clone());
            state.creative.reconcile(
                &a.facts,
                &committed,
                &all_characters,
                &value.background.target_time,
                self.context.transcript.len() + 1,
            )?;
            for event in state.creative.events.iter().filter(|e| {
                a.facts.events.iter().any(|n| n.id == e.id)
                    || a.facts.event_updates.iter().any(|n| n.id == e.id)
            }) {
                if let Some(id) = &event.source_direction {
                    let source = state
                        .directions()
                        .map(|d| &d.episode)
                        .chain(state.ended.iter().map(|d| &d.direction.episode))
                        .find(|e| &e.id == id)
                        .ok_or_else(|| invalid("event cites an unknown creative direction"))?;
                    if event.evidence.iter().any(|e| e.turn < source.created_turn) {
                        return Err(invalid("event predates its claimed creative direction"));
                    }
                }
            }
            let minutes = (timestamp(&value.background.target_time)?
                - timestamp(&self.drama_start_time)?)
            .as_seconds_f64()
                / 60.0;
            // The event ledger already describes what is happening; do not ask
            // the model to repeat it in each direction review.
            for review in &mut a.reviews {
                let related: Vec<_> = state
                    .creative
                    .events
                    .iter()
                    .filter(|event| {
                        event.source_direction.as_deref() == Some(review.episode_id.as_str())
                    })
                    .collect();
                validate_direction_events(&review.status, &related)?;
            }
            state.advance_with(
                crate::domain::drama::AdvanceCtx {
                    config: c,
                    player: &self.context.session.player_character,
                    seed: &seed,
                    turn: self.context.transcript.len() + 1,
                    at: &value.background.target_time,
                    minutes,
                    window_turns: &turns,
                },
                a,
            )?;
        } else {
            if value.drama.is_some() || !value.appearances.is_empty() {
                return Err(invalid("disabled drama must not return assessments"));
            }
            self.state.drama = None;
        }
        self.state.background = next;
        self.state.through_time = Some(value.background.target_time.clone());
        self.state
            .observed_through_turn_id
            .clone_from(&self.context.session.last_turn_id);
        self.output = Some(value.clone());
        Ok(())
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
    pub fn writer_input(&self) -> Result<String> {
        self.world_inputs()?
            .writer_input(Some(&self.state), self.context.transcript.len() + 1)
    }
    pub fn visible_changes(&self) -> Option<&[crate::domain::background::Perceptible]> {
        self.output
            .as_ref()
            .map(|o| o.background.visible.as_slice())
    }
}

#[cfg(test)]
mod direction_event_tests {
    use super::*;
    use crate::domain::drama::{
        Status,
        events::{ActualEvent, EventStatus},
    };

    #[test]
    fn direction_status_tracks_activity_and_waiting_needs_player_choice() {
        assert!(validate_direction_events(&Status::Completed, &[]).is_ok());
        assert!(validate_direction_events(&Status::Active, &[]).is_err());
        assert!(validate_direction_events(&Status::Waiting, &[]).is_err());
        let mut event = ActualEvent {
            id: "event".into(),
            source_direction: Some("direction".into()),
            actors: vec!["香草".into()],
            cause: "询问床位".into(),
            matter: "比较住宿安排".into(),
            changes: vec![],
            unresolved: vec!["等待回答".into()],
            player_dependency: None,
            status: EventStatus::Active,
            evidence: vec![],
        };
        assert!(validate_direction_events(&Status::Active, &[&event]).is_ok());
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
        event.status = EventStatus::Waiting;
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
        event.player_dependency = Some("嘉祥选择床型".into());
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_ok());
        // Ending creative emphasis does not cancel the outstanding event.
        assert!(validate_direction_events(&Status::Completed, &[&event]).is_ok());
        event.unresolved.clear();
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
        event.status = EventStatus::Active;
        assert!(validate_direction_events(&Status::Active, &[&event]).is_ok());
        event.status = EventStatus::Paused;
        assert!(validate_direction_events(&Status::Paused, &[&event]).is_ok());
        assert!(validate_direction_events(&Status::Active, &[&event]).is_err());
        event.status = EventStatus::Completed;
        assert!(validate_direction_events(&Status::Waiting, &[&event]).is_err());
    }
}
