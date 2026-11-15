//! Algorithm fixtures enter through the same acceptance boundary as the runtime.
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
use nekos::contracts::persistence::{ArchivedTurn, Session};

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
    };
    let bg = planner.check_background(nekos::components::planning::Background::new(background))?;
    let mut raw = vec![
        RecognitionResult::Persona(nekos::components::planning::PersonaResult {
            eligibility: assessment.eligibility,
            appearances,
        }),
        RecognitionResult::Interaction(nekos::components::planning::InteractionResult {
            activity_recheck: None,
            activity_turns: assessment.activity_turns,
            required_actors: assessment.required_actors,
            pending_requests: assessment.pending_requests,
        }),
        RecognitionResult::Events(nekos::components::planning::EventsResult {
            reviews: assessment.reviews,
            facts: assessment.facts,
            block_new_reason: assessment.block_new_reason,
        }),
    ];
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
    Ok(planner.state().drama.as_ref().unwrap().clone())
}

fn settings(ctx: Boundary<'_>) -> nekos::Result<CheckedPlanningConfig> {
    let characters = ctx.config.characters().to_vec();
    Ok(CheckedPlanningConfig::new(
        PlanningConfig {
            characters,
            relationships: nekos::components::planning::relationship::Config {
                enabled: false,
                base_probability: 0.0,
                missed_probability_step: 0.02,
                groups: vec![],
                candidates: vec![],
            },
            instructions: [
                PlanningTask::Background,
                PlanningTask::Persona,
                PlanningTask::Interaction,
                PlanningTask::Events,
                PlanningTask::Characterizations,
                PlanningTask::ReactiveGate,
            ]
            .into_iter()
            .map(|task| (task, "fixture instructions".into()))
            .collect(),
            input_windows: [
                (PlanningTask::Background, 8),
                (PlanningTask::Persona, 8),
                (PlanningTask::Interaction, 8),
                (PlanningTask::Events, 8),
                (PlanningTask::Characterizations, 8),
                (PlanningTask::Relationships, 8),
                (PlanningTask::Coupling, 8),
                (PlanningTask::ReactiveGate, 4),
            ]
            .into_iter()
            .collect(),
        },
        Some(ctx.config.clone()),
    )?)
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
        PlanningState {
            drama: Some(state.clone()),
            through_time: Some(previous.clone()),
            ..Default::default()
        },
        settings,
        StoryContext {
            session: Session {
                id: "fixture".into(),
                player_character: ctx.player.into(),
                last_turn_id: ctx
                    .turn
                    .checked_sub(1)
                    .filter(|n| *n > 0)
                    .map(|n| format!("turn-{n}")),
                context_revision: 0,
                scene_id: None,
                fork_origin: None,
            },
            current_time: previous.clone(),
            scene_context: String::new(),
            transcript: (1..ctx.turn)
                .map(|turn| TranscriptTurn {
                    turn: ArchivedTurn {
                        id: format!("turn-{turn}"),
                        session_id: "fixture".into(),
                        parent_turn_id: None,
                        request_id: format!("request-{turn}"),
                        turn_sequence: u64::try_from(turn).unwrap(),
                        user_input: String::new(),
                        end_time: previous.clone(),
                    },
                    narrative: "committed fixture".into(),
                })
                .collect(),
        },
        String::new(),
        ctx.seed_material.into(),
    )
}
