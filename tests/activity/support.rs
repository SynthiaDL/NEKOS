use nekos::components::planning::drama::activity::{
    Activity, ActivityScene, DurationBasis, Span, State, Turn,
};
use nekos::components::planning::drama::realization::{Profile, Relation, Scale, Target};
use strum::VariantArray;

pub(super) fn default_profiles() -> Vec<Profile> {
    Scale::VARIANTS
        .iter()
        .copied()
        .map(|scale| Profile {
            scale,
            scale_weight: 1,
            relation_weight: 1,
            required: false,
            relation: Relation::Participation,
            target: Target::SceneNpc,
        })
        .collect()
}
use nekos::components::planning::drama::{
    DramaConfig, DramaState, Eligibility, Facet, Impact, InterventionAssessment,
};
pub(super) fn activity(names: &[&str], _turn: usize) -> Activity {
    Activity {
        matter: "committed activity".into(),
        participants: names.iter().map(|s| (*s).into()).collect(),
        shortest: Span::FewMinutes,
        longest: Span::QuarterHour,
        duration_basis: DurationBasis::CommonSense,
        continues: None,
        since: None,
    }
}
pub(super) fn history(first: Vec<Activity>, mut second: Vec<Activity>) -> State {
    for (i, a) in second.iter_mut().enumerate() {
        if first
            .get(i)
            .is_some_and(|p| p.participants == a.participants)
        {
            a.continues = Some(i);
        }
    }
    chain(vec![first, second], &["a", "b", "c", "player"])
}
pub(super) fn fixture(
    participants: &[&str],
) -> (DramaConfig, InterventionAssessment, DramaState, Vec<String>) {
    let actors = vec!["a".into(), "b".into(), "c".into()];
    let mut config = nekos::components::planning::config::file::load_drama_config(
        std::path::Path::new("planning.toml"),
    )
    .unwrap()
    .unwrap()
    .into_unchecked();
    config.characterizations_mut().enabled = false;
    config.characterizations_mut().candidates.clear();
    config.event_designer_mut().comedy_review_enabled = false;
    config.event_designer_mut().facet_comedy.enabled = false;
    config.event_designer_mut().reactive_comedy.enabled = false;
    config.event_designer_mut().comedy_escalation.enabled = false;
    config.event_designer_mut().environment.enabled = false;
    config.event_designer_mut().wish.enabled = false;
    config.event_designer_mut().wish.partner_selection =
        nekos::components::planning::drama::WishPartnerSelectionConfig::Uniform {
            include_player: true,
            allow_solo: true,
        };
    config.intervention_mut().counterpart_selection =
        nekos::components::planning::drama::CounterpartSelectionConfig::Uniform {};
    config.intervention_mut().activity_coupling.enabled = false;
    config
        .intervention_mut()
        .activity_coupling
        .strong_coupling_allowed_facets
        .clear();
    config.intervention_mut().cooldown_turns = 2;
    config.intervention_mut().sampling_seed = None;
    *config.facets_mut() = vec![Facet {
        id: "play".into(),
        characters: actors.clone(),
        description: "play".into(),
        boundary: None,
        impact: Impact::SingleOrMultiBeat,
        comedy_eligible: true,
        wish_eligible: true,
        profiles: default_profiles()
            .into_iter()
            .filter(|p| p.scale == Scale::SingleBeat)
            .collect(),
    }];
    *config.turn_pressure_mut() = 1.0;
    *config.minute_cap_mut() = 30.0;
    *config.minutes_per_pressure_mut() = 5.0;
    *config.probability_divisor_mut() = 12.0;
    *config.cast_size_weights_mut() = nekos::components::planning::CastSizeWeights {
        single: 1,
        pair: 2,
        trio: 1,
    };
    let assessment = InterventionAssessment {
        reviews: vec![],
        block_new_reason: None,
        facts: nekos::components::planning::drama::events::FactReview::default(),
        activity_turns: vec![],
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
    let mut state = DramaState::default();
    state.activities = history(
        vec![activity(participants, 1)],
        vec![activity(participants, 2)],
    );
    state.pressure = 7.0;
    state.cooldown_remaining = 2;
    (config, assessment, state, actors)
}

pub(super) fn advance(
    config: &DramaConfig,
    assessment: &InterventionAssessment,
    state: &mut DramaState,
    actors: &[String],
    seed: usize,
) {
    {
        crate::planning_test_support::advance(
            state,
            assessment,
            crate::planning_test_support::Boundary {
                config: &(config).clone().check(actors).unwrap(),
                player: "player",
                seed_material: &seed.to_string(),
                turn: 3,
                at: DRAW_AT,
                minutes: 0.0,
            },
        )
        .map(|next| *state = next)
    }
    .unwrap();
}

pub(super) fn chain(batches: Vec<Vec<Activity>>, names: &[&str]) -> State {
    chain_from(batches, names, &[])
}

/// `starts[i]` is when turn i+1 began; missing entries began long ago.
pub(super) fn chain_from(batches: Vec<Vec<Activity>>, names: &[&str], starts: &[&str]) -> State {
    chain_scenes(
        batches.into_iter().map(|b| (b, vec![])).collect(),
        names,
        starts,
    )
}

pub(super) fn chain_scenes(
    batches: Vec<(Vec<Activity>, Vec<ActivityScene>)>,
    names: &[&str],
    starts: &[&str],
) -> State {
    let mut state = State::default();
    let mut turns: Vec<_> = batches
        .into_iter()
        .enumerate()
        .map(|(i, (activities, scenes))| Turn {
            turn: i + 1,
            scenes,
            activities,
        })
        .collect();
    for i in 1..turns.len() {
        let (previous, current) = turns.split_at_mut(i);
        for a in &mut current[0].activities {
            a.continues = previous
                .last()
                .unwrap()
                .activities
                .iter()
                .position(|old| old.matter == a.matter && old.participants == a.participants);
        }
    }
    let committed: Vec<_> = turns.iter().map(|t| (t.turn, "committed")).collect();
    state
        .refresh(
            &turns,
            &committed,
            &names.iter().map(|n| (*n).into()).collect::<Vec<_>>(),
        )
        .unwrap();
    let starts: Vec<String> = starts.iter().map(|s| (*s).into()).collect();
    state.stamp(
        &|turn| Some(starts.get(turn - 1).cloned().unwrap_or(LONG_AGO.into())),
        &|_| None,
    );
    state
}

pub(super) fn scene(
    matter: &str,
    names: &[&str],
    continues: Option<usize>,
    range: (Span, Span),
) -> ActivityScene {
    ActivityScene {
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
