//! Algorithm fixtures enter through the same acceptance boundary as the runtime.
#[path = "planning_config.rs"]
pub mod fixture;

use nekos::components::context::{StoryContext, TranscriptTurn};
use nekos::components::planning::background::{BackgroundAction, BackgroundUpdate};
use nekos::components::planning::config::{CheckedPlanningConfig, PlanningConfig};
use nekos::components::planning::drama::{
    AppearanceBatch, ConfigChecked, DramaConfig, DramaState, InterventionAssessment,
};
use nekos::components::planning::state::PlanningState;
use nekos::components::planning::{
    PlanningTask, Recognition, RecognitionResult, WorldPlanningSession,
};
use nekos_contracts::persistence::{ArchivedTurn, Session};

#[allow(dead_code)]
pub fn drama_writer_contracts() -> nekos::components::planning::drama::brief::DramaWriterContracts {
    fixture::checked().writer_contracts().drama.unwrap()
}

pub fn drama_config() -> DramaConfig {
    let (_, drama) = fixture::checked().into_unchecked();
    drama.expect("fixture enables drama").into_unchecked()
}

#[derive(Clone, Copy)]
pub struct Boundary<'a> {
    pub config: &'a DramaConfig<ConfigChecked>,
    pub player: &'a str,
    pub seed_material: &'a str,
    pub turn: usize,
    pub at: &'a str,
    pub minutes: f64,
}

pub fn advance(
    state: &DramaState,
    assessment: &InterventionAssessment,
    ctx: Boundary<'_>,
) -> nekos::Result<DramaState> {
    advance_with_turn_tone(state, assessment, ctx, None, |_| ()).map(|(state, ())| state)
}

/// Supply a turn tone through recognition acceptance and inspect the resulting planning session.
pub fn advance_with_turn_tone<T>(
    state: &DramaState,
    assessment: &InterventionAssessment,
    ctx: Boundary<'_>,
    turn_tone: Option<nekos::components::planning::drama::events::TurnToneVerdict>,
    inspect: impl FnOnce(&WorldPlanningSession<'_>) -> T,
) -> nekos::Result<(DramaState, T)> {
    advance_with_gates(state, assessment, ctx, (turn_tone, None, None), inspect)
}

/// Supply turn tone, environment, and wish gates through recognition acceptance.
#[allow(dead_code)]
pub fn advance_with_gates<T>(
    state: &DramaState,
    assessment: &InterventionAssessment,
    ctx: Boundary<'_>,
    gates: (
        Option<nekos::components::planning::drama::events::TurnToneVerdict>,
        Option<nekos::components::planning::drama::events::EnvironmentGateVerdict>,
        Option<nekos::components::planning::drama::events::WishGateVerdict>,
    ),
    inspect: impl FnOnce(&WorldPlanningSession<'_>) -> T,
) -> nekos::Result<(DramaState, T)> {
    let (turn_tone, environment_gate, wish_gate) = gates;
    let settings = settings(ctx)?;
    let mut planner = session(state, ctx, &settings)?;
    let appearances = planner
        .context()
        .transcript
        .iter()
        .map(|t| t.turn.turn_number().unwrap())
        .filter(|turn| *turn > state.appearances_through_turn)
        .map(|turn| AppearanceBatch {
            turn,
            facets: vec![],
        })
        .collect();
    let foreground: Vec<_> = assessment
        .eligibility
        .iter()
        .filter(|e| e.available || e.present)
        .map(|e| e.actor.clone())
        .collect();
    let mut assessment = assessment.clone();
    assessment.activity_turns = planner
        .context()
        .transcript
        .iter()
        .map(|t| t.turn.turn_number().unwrap())
        .filter(|turn| *turn > state.activities.recognized_through_turn)
        .map(|turn| nekos::components::planning::drama::activity::Turn {
            turn,
            scenes: vec![],
            activities: vec![],
        })
        .collect();
    let background = BackgroundUpdate {
        target_time: ctx.at.into(),
        foreground: foreground.clone(),
        visible: vec![],
        updates: ctx
            .config
            .characters()
            .iter()
            .filter(|a| a.as_str() != ctx.player && !foreground.contains(a))
            .map(|actor| BackgroundAction {
                actor: actor.clone(),
                location: "background fixture".into(),
                action: "resting".into(),
            })
            .collect(),
        offscreen_exits: vec![],
    };
    let bg = planner.check_background(nekos::components::planning::Background::new(background))?;
    let mut raw = vec![
        RecognitionResult::Persona(nekos::components::planning::PersonaResult {
            eligibility: assessment.eligibility,
            appearances,
        }),
        RecognitionResult::Interaction(nekos::components::planning::InteractionResult {
            activity_turns: assessment.activity_turns,
            pending_requests: assessment.pending_requests,
        }),
        RecognitionResult::Events(nekos::components::planning::EventsResult {
            reviews: assessment.reviews,
            facts: assessment.facts,
        }),
    ];
    if let Some(tone) = turn_tone {
        raw.push(RecognitionResult::TurnTone(tone));
    }
    if let Some(gate) = environment_gate {
        raw.push(RecognitionResult::EnvironmentGate(gate));
    }
    if let Some(gate) = wish_gate {
        raw.push(RecognitionResult::WishGate(gate));
    }
    if let Some(coupling) = &state.activity_coupling {
        raw.push(RecognitionResult::Coupling(coupling.clone()));
    }
    let checked = raw
        .into_iter()
        .map(|value| planner.check_recognition(Recognition::new(value), &bg))
        .collect::<nekos::Result<_>>()?;
    let deferred = planner.characterization_template()?;
    planner
        .prepare_recognitions(bg, checked)?
        .apply(&mut planner)?;
    if let Some(drawn) = deferred
        .map(|template| template.narrow(&planner))
        .transpose()?
        .flatten()
    {
        let checked = drawn.check_output(nekos::components::planning::CharacterizationsResult {
            characterizations: vec![],
        })?;
        planner.apply_draw_characterizations(checked)?;
    }
    let inspected = inspect(&planner);
    Ok((planner.state().drama.as_ref().unwrap().clone(), inspected))
}

fn settings(ctx: Boundary<'_>) -> nekos::Result<CheckedPlanningConfig> {
    use nekos::components::context::{HistoryPolicy, PrefixScope};
    let characters = ctx.config.characters().to_vec();
    let compact = |limit, retain| HistoryPolicy::compact(limit, retain).unwrap();
    Ok(CheckedPlanningConfig::new(
        PlanningConfig::from_data(nekos::components::planning::config::PlanningConfigData {
            writer_policies: [(
                "fixture-writer".into(),
                nekos::components::planning::config::WriterPolicy {
                    character_probability: 1.0,
                    plot_probability: 1.0,
                    motive_probability: 1.0,
                },
            )]
            .into(),
            characters,
            background: nekos::components::planning::config::BackgroundContextConfig {
                history: HistoryPolicy::full(),
                prefix_scope: PrefixScope::Private,
                contract: "Fixture background contract".into(),
            },
            protocol_correction: "Fixture protocol correction".into(),
            histories: nekos::components::planning::config::PlannerHistoryConfig {
                foreground: HistoryPolicy::full(),
                persona: compact(55_000, 8),
                relationships: compact(60_000, 8),
                characterizations: compact(65_000, 8),
                interaction: compact(55_000, 8),
                events: compact(70_000, 8),
                turn_tone: compact(40_000, 4),
                environment_gate: compact(40_000, 8),
                wish_gate: compact(45_000, 6),
            },
            persona_metric_window: 8,
            relationships_opportunity_window: 8,
            characterizations_metric_window: 8,
            relationships: nekos::components::planning::relationship::Config {
                enabled: false,
                base_probability: 0.0,
                missed_probability_step: 0.02,
                groups: vec![],
                candidates: vec![],
                writer_contract: String::new(),
            },
            instructions: [
                PlanningTask::Background,
                PlanningTask::Foreground,
                PlanningTask::Persona,
                PlanningTask::Interaction,
                PlanningTask::Events,
                PlanningTask::Characterizations,
                PlanningTask::TurnTone,
                PlanningTask::EnvironmentGate,
                PlanningTask::WishGate,
            ]
            .into_iter()
            .map(|task| (task, "fixture instructions".into()))
            .collect(),
        }),
        Some(ctx.config.clone()),
    )?)
}

#[derive(Clone, Copy)]
pub struct StoryFixture<'a> {
    pub session_id: &'a str,
    pub player: &'a str,
    pub current_time: &'a str,
    pub scene_context: &'a str,
    pub turns: u64,
    pub set_last_turn_id: bool,
    pub request_prefix: &'a str,
    pub user_input: &'a str,
    pub narrative: fn(u64) -> String,
}

pub fn story_context(fixture: StoryFixture<'_>) -> StoryContext {
    StoryContext {
        session: Session {
            id: fixture.session_id.into(),
            player_character: fixture.player.into(),
            last_turn_id: (fixture.set_last_turn_id && fixture.turns > 0)
                .then(|| format!("turn-{}", fixture.turns)),
            context_revision: 0,
            scene_id: None,
            fork_origin: None,
        },
        current_time: fixture.current_time.into(),
        scene_context: fixture.scene_context.into(),
        transcript: (1..=fixture.turns)
            .map(|turn| TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("turn-{turn}"),
                    session_id: fixture.session_id.into(),
                    parent_turn_id: None,
                    request_id: format!("{}-{turn}", fixture.request_prefix),
                    turn_sequence: turn,
                    user_input: fixture.user_input.into(),
                    end_time: fixture.current_time.into(),
                },
                narrative: (fixture.narrative)(turn),
            })
            .collect(),
    }
}

pub fn session<'cfg>(
    state: &DramaState,
    ctx: Boundary<'_>,
    settings: &'cfg CheckedPlanningConfig,
) -> nekos::Result<WorldPlanningSession<'cfg>> {
    let at = time::OffsetDateTime::parse(ctx.at, &time::format_description::well_known::Rfc3339)?;
    let previous = at - time::Duration::seconds_f64(ctx.minutes * 60.0);
    let previous = previous.format(&time::format_description::well_known::Rfc3339)?;
    WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(PlanningState {
            drama: Some(state.clone()),
            through_time: Some(previous.clone()),
            ..Default::default()
        })
        .check()?,
        settings,
        story_context(StoryFixture {
            session_id: "fixture",
            player: ctx.player,
            current_time: &previous,
            scene_context: "",
            turns: u64::try_from(ctx.turn.saturating_sub(1)).unwrap(),
            set_last_turn_id: true,
            request_prefix: "request",
            user_input: "",
            narrative: |_| "committed fixture".into(),
        }),
        String::new(),
        ctx.seed_material.into(),
        "fixture-writer",
    )
}
