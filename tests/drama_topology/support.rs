use nekos::domain::drama::{
    DramaConfig, Eligibility, Facet, Impact, InterventionAssessment, InterventionConfig,
    InterventionState,
    realization::{Scale, default_profiles},
    topology::{DurationBasis, Kind, Scene, Span, State, Structure, Turn},
};

pub(super) fn structure(kind: Kind, names: &[&str], _turn: usize) -> Structure {
    let activity = matches!(kind, Kind::Dyadic | Kind::Group);
    Structure {
        kind,
        participants: names.iter().map(|s| (*s).into()).collect(),
        initiators: vec![names.iter().min().unwrap().to_string()],
        matter: "committed".into(),
        shortest: activity.then_some(Span::FewMinutes),
        longest: activity.then_some(Span::QuarterHour),
        duration_basis: activity.then_some(DurationBasis::CommonSense),
        since: None,
    }
}

pub(super) fn history(first: Vec<Structure>, second: Vec<Structure>) -> State {
    let mut state = State::default();
    state
        .refresh(
            &[
                Turn {
                    turn: 1,
                    scenes: vec![],
                    structures: first,
                },
                Turn {
                    turn: 2,
                    scenes: vec![],
                    structures: second,
                },
            ],
            &[(1, "committed".into()), (2, "committed".into())],
            &["a".into(), "b".into(), "c".into(), "player".into()],
        )
        .unwrap();
    state.stamp(&|_| Some(LONG_AGO.into()));
    state
}

pub(super) fn fixture(
    kind: Kind,
    participants: &[&str],
) -> (
    DramaConfig,
    InterventionAssessment,
    InterventionState,
    Vec<String>,
) {
    let actors = vec!["a".into(), "b".into(), "c".into()];
    let config = DramaConfig {
        characterizations: Default::default(),
        enabled: true,
        event_designer: nekos::domain::drama::events::DesignerConfig::default(),
        intervention: InterventionConfig::default(),
        facets: vec![Facet {
            id: "play".into(),
            characters: actors.clone(),
            description: "play".into(),
            boundary: None,
            impact: Impact::SingleOrMultiBeat,
            planner_interruptible: true,
            profiles: default_profiles()
                .into_iter()
                .filter(|p| p.scale == Scale::SingleBeat)
                .collect(),
        }],
        turn_pressure: 1.0,
        minute_cap: 30.0,
        minutes_per_pressure: 5.0,
        probability_divisor: 12.0,
        actor_history_window: 8,
        facet_history_window: 8,
        input_windows: [
            nekos::components::planning::PlanningTask::Background,
            nekos::components::planning::PlanningTask::Persona,
            nekos::components::planning::PlanningTask::Interaction,
            nekos::components::planning::PlanningTask::Events,
            nekos::components::planning::PlanningTask::Metrics,
            nekos::components::planning::PlanningTask::Characterizations,
            nekos::components::planning::PlanningTask::Coupling,
        ]
        .into_iter()
        .map(|t| (t, 8))
        .collect(),
        cast_weights: [1, 2, 1],
    };
    let assessment = InterventionAssessment {
        characterizations: vec![],
        metrics: None,
        reviews: vec![],
        block_new_reason: None,
        facts: nekos::domain::drama::events::FactReview::default(),
        topology_turns: vec![],
        required_actors: vec![],
        pending_requests: vec![],
        eligibility: actors
            .iter()
            .map(|a| Eligibility {
                actor: a.clone(),
                available: true,
                exclusions: vec![],
                active_facets: vec![],
                present: true,
            })
            .collect(),
    };
    let state = InterventionState {
        topology: history(
            vec![structure(kind, participants, 1)],
            vec![structure(kind, participants, 2)],
        ),
        pressure: 7.0,
        cooldown_remaining: 2,
        ..Default::default()
    };
    (config, assessment, state, actors)
}

pub(super) fn advance(
    config: &DramaConfig,
    assessment: &InterventionAssessment,
    state: &mut InterventionState,
    actors: &[String],
    seed: usize,
) {
    state
        .advance_with(
            nekos::domain::drama::AdvanceCtx {
                config: &(config).clone().into_validated(actors).unwrap(),
                player: "player",
                seed: &seed.to_string(),
                turn: 3,
                at: DRAW_AT,
                minutes: 0.0,
                window_turns: &[1, 2],
            },
            assessment,
        )
        .unwrap();
}

pub(super) fn chain(batches: Vec<Vec<Structure>>, names: &[&str]) -> State {
    chain_from(batches, names, &[])
}

/// `starts[i]` is when turn i+1 began; missing entries began long ago.
pub(super) fn chain_from(batches: Vec<Vec<Structure>>, names: &[&str], starts: &[&str]) -> State {
    chain_scenes(
        batches.into_iter().map(|b| (b, vec![])).collect(),
        names,
        starts,
    )
}

pub(super) fn chain_scenes(
    batches: Vec<(Vec<Structure>, Vec<Scene>)>,
    names: &[&str],
    starts: &[&str],
) -> State {
    let mut state = State::default();
    let turns: Vec<_> = batches
        .into_iter()
        .enumerate()
        .map(|(i, (structures, scenes))| Turn {
            turn: i + 1,
            scenes,
            structures,
        })
        .collect();
    let committed: Vec<_> = turns.iter().map(|t| (t.turn, "committed".into())).collect();
    state
        .refresh(
            &turns,
            &committed,
            &names.iter().map(|n| (*n).into()).collect::<Vec<_>>(),
        )
        .unwrap();
    let starts: Vec<String> = starts.iter().map(|s| (*s).into()).collect();
    state.stamp(&|turn| Some(starts.get(turn - 1).cloned().unwrap_or(LONG_AGO.into())));
    state
}

pub(super) fn scene(
    matter: &str,
    names: &[&str],
    continues: Option<usize>,
    range: (Span, Span),
) -> Scene {
    Scene {
        matter: matter.into(),
        participants: names.iter().map(|s| (*s).into()).collect(),
        shortest: range.0,
        longest: range.1,
        duration_basis: DurationBasis::CommonSense,
        continues,
        since: None,
    }
}

pub(super) const DRAW_AT: &str = "2026-10-04T10:00:00Z";
pub(super) const LONG_AGO: &str = "2026-10-04T06:00:00Z";
