//! Each function selects typed business inputs before rendering a transport request.
use super::{
    EventsResult, InteractionResult, MetricsResult, PersonaResult, PlanningRequest, PlanningTask,
    Result, StructuredRequest, WorldPlanningSession, invalid,
};
use crate::components::context::TranscriptTurn;
use crate::components::planning::characterization::Candidate;
use crate::components::planning::drama::brief::DirectionBrief;
use crate::components::planning::drama::brief::FacetBrief;
use crate::components::planning::drama::events::ActualEvent;
use crate::components::planning::drama::events::EventStatus;
use crate::components::planning::drama::projection::CreativeView;
use crate::inference::types::CallOptions;
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Serialize)]
pub(crate) struct CommittedTurn<'a> {
    pub turn: u64,
    user_input: &'a str,
    narrative: &'a str,
}
impl<'a> From<&'a TranscriptTurn> for CommittedTurn<'a> {
    fn from(t: &'a TranscriptTurn) -> Self {
        Self {
            turn: t.turn.turn_sequence,
            user_input: &t.turn.user_input,
            narrative: &t.narrative,
        }
    }
}
#[derive(Serialize)]
struct TurnRef {
    turn: u64,
}
#[derive(Serialize)]
struct CommonInput<'a, D> {
    protocol: &'static str,
    phase: &'a str,
    committed_time: &'a str,
    scene: &'a str,
    session_canon: &'a str,
    player_character: &'a str,
    characters: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    current_input: Option<&'a str>,
    committed_turns: Vec<CommittedTurn<'a>>,
    drama: D,
}
#[derive(Serialize)]
struct RecognitionInput<'a, D> {
    #[serde(flatten)]
    common: CommonInput<'a, D>,
    foreground: &'a [String],
}
#[derive(Serialize)]
struct BackgroundInput<'a> {
    #[serde(flatten)]
    common: CommonInput<'a, BackgroundDrama<'a>>,
    previously_settled_at: &'a Option<String>,
    background: &'a crate::components::planning::background::BackgroundState,
    contract: &'static str,
}
#[derive(Serialize)]
struct BackgroundDrama<'a> {
    state: BackgroundState<'a>,
}
#[derive(Serialize)]
struct BackgroundState<'a> {
    protected_actors: Option<&'a BTreeSet<String>>,
    directions: Option<Vec<DirectionBrief<'a>>>,
    actual_events: Vec<&'a ActualEvent>,
    paused_events: Vec<&'a ActualEvent>,
}
#[derive(Serialize)]
struct RecognitionState<'a, C> {
    directions: Vec<DirectionBrief<'a>>,
    creative: C,
}
#[derive(Serialize)]
struct EventCreative<'a> {
    events: Vec<&'a ActualEvent>,
    hooks: Vec<crate::components::planning::proposals::HookView<'a>>,
}
#[derive(Serialize)]
struct InteractionState<'a> {
    creative: InteractionCreative<'a>,
}
#[derive(Serialize)]
struct InteractionCreative<'a> {
    events: Vec<&'a ActualEvent>,
}
#[derive(Serialize)]
struct PreviousScene<'a> {
    index: usize,
    matter: &'a str,
    participants: &'a [String],
}
#[derive(Serialize)]
struct PreviousScenes<'a> {
    turn: usize,
    scenes: Vec<PreviousScene<'a>>,
}
#[derive(Serialize)]
struct PersonaInput<'a> {
    enabled: bool,
    metric_window: Vec<TurnRef>,
    appearance_turns: Vec<TurnRef>,
    catalog: Vec<FacetBrief<'a>>,
}
#[derive(Serialize)]
struct InteractionInput<'a> {
    enabled: bool,
    topology_turns: Vec<TurnRef>,
    previous_scenes: Option<PreviousScenes<'a>>,
    state: InteractionState<'a>,
}
#[derive(Serialize)]
struct EventInput<'a> {
    enabled: bool,
    event_turns: Vec<TurnRef>,
    state: RecognitionState<'a, EventCreative<'a>>,
}
#[derive(Serialize)]
struct MetricInput {
    enabled: bool,
    metric_window: Vec<TurnRef>,
    metrics_ready: bool,
}
#[derive(Serialize)]
struct CharacterizationContext<'a> {
    directions: Vec<DirectionBrief<'a>>,
    events: Vec<&'a ActualEvent>,
}
#[derive(Serialize)]
struct CandidateView<'a> {
    id: &'a str,
    actor: &'a str,
    facet_id: &'a str,
    counterpart: &'a str,
    characterization: &'a str,
    prerequisite: &'a str,
}
impl<'a> From<&'a Candidate> for CandidateView<'a> {
    fn from(c: &'a Candidate) -> Self {
        Self {
            id: &c.id,
            actor: &c.actor,
            facet_id: &c.facet_id,
            counterpart: &c.counterpart,
            characterization: &c.characterization,
            prerequisite: &c.prerequisite,
        }
    }
}
#[derive(Serialize)]
struct CharacterizationInput<'a> {
    enabled: bool,
    metric_window: Vec<TurnRef>,
    characterization_candidates: Vec<CandidateView<'a>>,
    characterization_context: CharacterizationContext<'a>,
}
#[derive(Serialize)]
struct CouplingInput<'a> {
    scene: &'a str,
    player_character: &'a str,
    current_input: &'a str,
    committed_turns: Vec<CommittedTurn<'a>>,
}
/// The committed evidence and world projections needed after the draw, captured by value.
pub(crate) struct CharacterizationSnapshot {
    committed_time: String,
    scene: String,
    session_canon: String,
    player_character: String,
    characters: Vec<String>,
    committed_turns: Vec<CharacterizationTurn>,
    foreground: Vec<String>,
    enabled: bool,
    metric_window: Vec<u64>,
    directions: Vec<crate::components::planning::drama::Direction>,
    events: Vec<ActualEvent>,
}
struct CharacterizationTurn {
    turn: u64,
    user_input: String,
    narrative: String,
}
impl CharacterizationSnapshot {
    pub(crate) fn request(
        self,
        request: &mut StructuredRequest,
        candidates: &[&Candidate],
    ) -> Result<()> {
        let input = RecognitionInput {
            common: CommonInput {
                protocol: "background-v16",
                phase: PlanningTask::Characterizations.label(),
                committed_time: &self.committed_time,
                scene: &self.scene,
                session_canon: &self.session_canon,
                player_character: &self.player_character,
                characters: &self.characters,
                current_input: None,
                committed_turns: self
                    .committed_turns
                    .iter()
                    .map(|t| CommittedTurn {
                        turn: t.turn,
                        user_input: &t.user_input,
                        narrative: &t.narrative,
                    })
                    .collect(),
                drama: CharacterizationInput {
                    enabled: self.enabled,
                    metric_window: self
                        .metric_window
                        .iter()
                        .map(|turn| TurnRef { turn: *turn })
                        .collect(),
                    characterization_candidates: candidates
                        .iter()
                        .map(|c| CandidateView::from(*c))
                        .collect(),
                    characterization_context: CharacterizationContext {
                        directions: self.directions.iter().map(|d| d.projection()).collect(),
                        events: self.events.iter().collect(),
                    },
                },
            },
            foreground: &self.foreground,
        };
        request.input = serde_json::to_string(&input)?.into();
        Ok(())
    }
}
impl WorldPlanningSession {
    pub(super) fn metric_window(&self, limit: usize) -> Vec<CommittedTurn<'_>> {
        self.context()
            .transcript
            .iter()
            .skip(self.context().transcript.len().saturating_sub(limit))
            .map(CommittedTurn::from)
            .collect()
    }
    fn common<'a, D>(
        &'a self,
        phase: &'a str,
        drama: D,
        turns: &BTreeSet<u64>,
        include_input: bool,
    ) -> CommonInput<'a, D> {
        CommonInput {
            protocol: "background-v16",
            phase,
            committed_time: &self.context().current_time,
            scene: &self.context().scene_context,
            session_canon: &self.context().character_canon,
            player_character: &self.context().session.player_character,
            characters: self.characters(),
            current_input: include_input.then_some(self.input()),
            committed_turns: self
                .context()
                .transcript
                .iter()
                .filter(|t| turns.contains(&t.turn.turn_sequence))
                .map(CommittedTurn::from)
                .collect(),
            drama,
        }
    }
    fn request_for<T: Serialize, O: schemars::JsonSchema>(
        task: PlanningTask,
        instructions: &str,
        input: &T,
    ) -> Result<StructuredRequest> {
        Ok(StructuredRequest {
            logical_context: None,
            name: task.label().into(),
            instructions: instructions.into(),
            developer_instructions: String::new(),
            input: serde_json::to_string(input)?.into(),
            schema: serde_json::to_value(schemars::schema_for!(O))?,
            options: CallOptions::default(),
        })
    }
    pub(super) fn background_request(
        &self,
        instructions: &crate::components::planning::config::PlanningInstructions,
    ) -> Result<StructuredRequest> {
        let state = self.state().drama.as_ref().filter(|_| self.drama_enabled());
        let drama = BackgroundDrama {
            state: BackgroundState {
                protected_actors: state.map(|s| &s.protected_actors),
                directions: state.map(|s| s.directions.iter().map(|d| d.projection()).collect()),
                actual_events: state
                    .into_iter()
                    .flat_map(|s| &s.creative.events)
                    .filter(|e| matches!(e.status, EventStatus::Active | EventStatus::Waiting))
                    .collect(),
                paused_events: state
                    .into_iter()
                    .flat_map(|s| &s.creative.events)
                    .filter(|e| e.status == EventStatus::Paused)
                    .collect(),
            },
        };
        let turns = self
            .recent_turns(PlanningTask::Background)
            .into_iter()
            .collect();
        let input = BackgroundInput {
            common: self.common("update", drama, &turns, true),
            previously_settled_at: &self.state().through_time,
            background: &self.state().background,
            contract: "Independent components run concurrently: background authors offscreen changes/jump endpoint, never a foreground ledger. Drama recognizes committed narrative and local creative lifecycle. No checkpoints, intermediate jump simulation or activity draws. Committed facts constrain invention but are not its only source.",
        };
        Self::request_for::<_, crate::components::planning::background::BackgroundUpdate>(
            PlanningTask::Background,
            instructions
                .get(&PlanningTask::Background)
                .ok_or_else(|| invalid("missing background instructions"))?,
            &input,
        )
    }
    pub fn coupling_request(&self) -> Result<Option<StructuredRequest>> {
        if !self.drama_enabled() {
            return Ok(None);
        }
        let config = self.drama_config()?;
        let gate = &config.intervention().activity_coupling;
        if !gate.enabled {
            return Ok(None);
        }
        let mut request =
            Self::request_for::<_, crate::components::planning::drama::ActivityCoupling>(
                PlanningTask::Coupling,
                &gate.instructions,
                &CouplingInput {
                    scene: &self.context().scene_context,
                    player_character: &self.context().session.player_character,
                    current_input: self.input(),
                    committed_turns: self.metric_window(self.input_window(PlanningTask::Coupling)),
                },
            )?;
        request.options.thinking_enabled = Some(true);
        Ok(Some(request))
    }
    fn recognition_request<D: Serialize, O: schemars::JsonSchema>(
        &self,
        task: PlanningTask,
        drama: D,
        turns: BTreeSet<u64>,
        rules: &str,
    ) -> Result<PlanningRequest> {
        let include_input = !matches!(
            task,
            PlanningTask::Persona | PlanningTask::Metrics | PlanningTask::Characterizations
        );
        let input = RecognitionInput {
            common: self.common(task.label(), drama, &turns, include_input),
            foreground: &self.state().background.foreground,
        };
        Ok(PlanningRequest {
            task,
            committed_turns: turns.into_iter().collect(),
            request: Self::request_for::<_, O>(task, rules, &input)?,
        })
    }
    pub(crate) fn characterization_snapshot(&self) -> Result<CharacterizationSnapshot> {
        let state = self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        let metric_window = self.recent_turns(PlanningTask::Characterizations);
        let context = self.context();
        Ok(CharacterizationSnapshot {
            committed_time: context.current_time.clone(),
            scene: context.scene_context.clone(),
            session_canon: context.character_canon.clone(),
            player_character: context.session.player_character.clone(),
            characters: self.characters().to_vec(),
            committed_turns: context
                .transcript
                .iter()
                .filter(|t| metric_window.contains(&t.turn.turn_sequence))
                .map(|t| CharacterizationTurn {
                    turn: t.turn.turn_sequence,
                    user_input: t.turn.user_input.clone(),
                    narrative: t.narrative.clone(),
                })
                .collect(),
            foreground: self.state().background.foreground.clone(),
            enabled: self.drama_enabled(),
            metric_window,
            directions: state.directions.clone(),
            events: state
                .creative
                .events
                .iter()
                .filter(|e| e.status.is_open())
                .cloned()
                .collect(),
        })
    }
    pub(crate) fn characterization_request(
        &self,
        rules: &str,
        candidates: &[&Candidate],
    ) -> Result<PlanningRequest> {
        let state = self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        let turns = self
            .recent_turns(PlanningTask::Characterizations)
            .into_iter()
            .collect();
        self.recognition_request::<_, super::super::tasks::CharacterizationsResult>(
            PlanningTask::Characterizations,
            CharacterizationInput {
                enabled: self.drama_enabled(),
                metric_window: self
                    .recent_turns(PlanningTask::Characterizations)
                    .into_iter()
                    .map(|turn| TurnRef { turn })
                    .collect(),
                characterization_candidates: candidates
                    .iter()
                    .map(|c| CandidateView::from(*c))
                    .collect(),
                characterization_context: CharacterizationContext {
                    directions: state.directions.iter().map(|d| d.projection()).collect(),
                    events: state
                        .creative
                        .events
                        .iter()
                        .filter(|e| e.status.is_open())
                        .collect(),
                },
            },
            turns,
            rules,
        )
    }
    fn persona_request(
        &self,
        state: &crate::components::planning::drama::DramaState,
        rules: &str,
    ) -> Result<PlanningRequest> {
        let mut turns: BTreeSet<_> = self
            .recent_turns(PlanningTask::Persona)
            .into_iter()
            .collect();
        let appearances: Vec<_> = self
            .context()
            .transcript
            .iter()
            .filter(|t| t.turn.turn_sequence > state.appearances_through_turn as u64)
            .map(|t| t.turn.turn_sequence)
            .collect();
        turns.extend(&appearances);
        self.recognition_request::<_, PersonaResult>(
            PlanningTask::Persona,
            PersonaInput {
                enabled: true,
                metric_window: turn_refs(self.recent_turns(PlanningTask::Persona)),
                appearance_turns: turn_refs(appearances),
                catalog: self
                    .drama_config()?
                    .facets()
                    .iter()
                    .map(FacetBrief::from)
                    .collect(),
            },
            turns,
            rules,
        )
    }
    fn interaction_request(
        &self,
        state: &crate::components::planning::drama::DramaState,
        rules: &str,
    ) -> Result<PlanningRequest> {
        let topology: Vec<_> = self
            .context()
            .transcript
            .iter()
            .filter(|t| t.turn.turn_sequence > state.topology.recognized_through_turn as u64)
            .map(|t| t.turn.turn_sequence)
            .collect();
        let mut turns: BTreeSet<_> = self
            .recent_turns(PlanningTask::Interaction)
            .into_iter()
            .collect();
        turns.extend(&topology);
        if let Some(last) = self.context().transcript.last() {
            turns.insert(last.turn.turn_sequence);
        }
        self.recognition_request::<_, InteractionResult>(
            PlanningTask::Interaction,
            InteractionInput {
                enabled: true,
                topology_turns: turn_refs(topology),
                previous_scenes: state.topology.turns.last().map(|t| PreviousScenes {
                    turn: t.turn,
                    scenes: t
                        .scenes
                        .iter()
                        .enumerate()
                        .map(|(index, s)| PreviousScene {
                            index,
                            matter: &s.matter,
                            participants: &s.participants,
                        })
                        .collect(),
                }),
                state: InteractionState {
                    creative: InteractionCreative {
                        events: state
                            .creative
                            .events
                            .iter()
                            .filter(|e| e.status.is_open())
                            .collect(),
                    },
                },
            },
            turns,
            rules,
        )
    }
    fn event_request(
        &self,
        state: &crate::components::planning::drama::DramaState,
        rules: &str,
    ) -> Result<PlanningRequest> {
        let event_start = match &self.state().observed_through_turn_id {
            Some(id) => {
                self.context()
                    .transcript
                    .iter()
                    .position(|t| &t.turn.id == id)
                    .ok_or_else(|| invalid("event observation boundary outside committed branch"))?
                    + 1
            }
            None => 0,
        };
        let event_turns: Vec<_> = self.context().transcript[event_start..]
            .iter()
            .map(|t| t.turn.turn_sequence)
            .collect();
        let mut turns: BTreeSet<_> = self
            .recent_turns(PlanningTask::Events)
            .into_iter()
            .collect();
        turns.extend(&event_turns);
        let view = CreativeView::new(state, true);
        self.recognition_request::<_, EventsResult>(
            PlanningTask::Events,
            EventInput {
                enabled: true,
                event_turns: turn_refs(event_turns),
                state: RecognitionState {
                    directions: state.directions.iter().map(|d| d.projection()).collect(),
                    creative: EventCreative {
                        events: view.events,
                        hooks: view.hooks,
                    },
                },
            },
            turns,
            rules,
        )
    }
    fn metric_request(&self, rules: &str) -> Result<PlanningRequest> {
        let mut turns: BTreeSet<_> = self
            .recent_turns(PlanningTask::Metrics)
            .into_iter()
            .collect();
        let window: Vec<_> = self
            .metric_window(self.drama_config()?.intervention().window)
            .into_iter()
            .map(|t| t.turn)
            .collect();
        turns.extend(&window);
        self.recognition_request::<_, MetricsResult>(
            PlanningTask::Metrics,
            MetricInput {
                enabled: true,
                metric_window: turn_refs(window),
                metrics_ready: true,
            },
            turns,
            rules,
        )
    }
    /// Each schema and history selection belongs to its own function contract.
    pub fn recognition_tasks(
        &self,
        instructions: &crate::components::planning::config::PlanningInstructions,
    ) -> Result<Vec<PlanningRequest>> {
        if !self.drama_enabled() {
            return Ok(Vec::new());
        }
        let state = self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        let rules = |task| {
            instructions
                .get(&task)
                .ok_or_else(|| invalid("missing function instructions"))
        };
        let mut requests = vec![
            self.persona_request(state, rules(PlanningTask::Persona)?)?,
            self.interaction_request(state, rules(PlanningTask::Interaction)?)?,
            self.event_request(state, rules(PlanningTask::Events)?)?,
        ];
        if self
            .context()
            .transcript
            .len()
            .min(self.drama_config()?.intervention().window)
            >= self.drama_config()?.intervention().minimum_samples
        {
            requests.push(self.metric_request(rules(PlanningTask::Metrics)?)?);
        }
        if self.drama_config()?.characterizations().enabled {
            requests.push(self.characterization_request(
                rules(PlanningTask::Characterizations)?,
                &self.characterization_candidates(),
            )?);
        }
        Ok(requests)
    }
}
fn turn_refs(turns: Vec<u64>) -> Vec<TurnRef> {
    turns.into_iter().map(|turn| TurnRef { turn }).collect()
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    use crate::components::context::CommittedContext;
    use crate::components::planning::world::WorldState;
    use crate::contracts::persistence::{ArchivedTurn, Session};

    #[test]
    fn characterization_snapshot_renders_the_original_committed_inputs() {
        let config =
            crate::config::RuntimeConfigFile::load(std::path::Path::new("runtime.toml")).unwrap();
        let context = CommittedContext {
            session: Session {
                id: "snapshot-session".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: Some("turn-1".into()),
                context_revision: 0,
            },
            current_time: "2026-10-20T12:00:00Z".into(),
            scene_context: "committed scene".into(),
            character_canon: "committed canon".into(),
            transcript: vec![TranscriptTurn {
                turn: ArchivedTurn {
                    id: "turn-1".into(),
                    session_id: "snapshot-session".into(),
                    parent_turn_id: None,
                    request_id: "request-1".into(),
                    turn_sequence: 1,
                    user_input: "committed user input".into(),
                    end_time: "2026-10-20T12:00:00Z".into(),
                },
                narrative: "committed narrative".into(),
            }],
        };
        let mut world = WorldState::default();
        world.background.foreground = vec!["巧克力".into(), "香草".into()];
        let planner = WorldPlanningSession::new(
            world,
            config.planner().as_ref().unwrap(),
            config.drama_designer().clone(),
            context,
            "uncommitted input".into(),
            "seed".into(),
        )
        .unwrap();
        let candidates = planner
            .characterization_candidates()
            .into_iter()
            .take(1)
            .cloned()
            .collect::<Vec<_>>();
        let selected = candidates.iter().collect::<Vec<_>>();
        let mut expected = planner
            .characterization_request("instructions", &selected)
            .unwrap()
            .request;
        let snapshot = planner.characterization_snapshot().unwrap();
        let before: serde_json::Value = serde_json::from_str(&expected.input.text()).unwrap();
        drop(planner);
        snapshot.request(&mut expected, &selected).unwrap();
        let after: serde_json::Value = serde_json::from_str(&expected.input.text()).unwrap();
        assert_eq!(before, after);
        assert_eq!(
            after["committed_turns"][0]["narrative"],
            "committed narrative"
        );
        assert!(after.get("current_input").is_none());
    }
}
