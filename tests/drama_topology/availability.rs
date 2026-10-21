use super::support::{
    LONG_AGO, advance, chain, chain_from, chain_scenes, fixture, scene, structure,
};
use nekos::components::planning::drama::DramaState;
use nekos::components::planning::drama::Eligibility;
use nekos::components::planning::drama::realization::Scale;
use nekos::components::planning::drama::realization::default_profiles;
use nekos::components::planning::drama::topology::AdjustmentAction;
use nekos::components::planning::drama::topology::Kind;
use nekos::components::planning::drama::topology::PendingRequest;
use nekos::components::planning::drama::topology::Span;
use std::collections::BTreeMap;

#[test]
fn leaving_follows_activity_time_not_turn_count() {
    let (config, assessment, mut initial, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    let broken = |state: &DramaState| {
        (0..1000)
            .filter(|seed| {
                let mut next = state.clone();
                advance(&config, &assessment, &mut next, &actors, *seed);
                !matches!(
                    next.topology.adjustments[0].action,
                    AdjustmentAction::Unchanged
                )
            })
            .count()
    };
    // Same two turns, a few-minutes-to-quarter-hour activity: started hours ago it ends; two
    // minutes in, it has not reached its shortest plausible length and holds.
    assert_eq!(broken(&initial), 1000);
    let ab = || structure(Kind::Dyadic, &["a", "b"], 1);
    initial.topology = chain_from(
        vec![vec![ab()], vec![ab()]],
        &["a", "b", "c", "player"],
        &["2026-10-04T09:58:00Z", "2026-10-04T09:59:00Z"],
    );
    assert_eq!(broken(&initial), 0);
    let mut next = initial.clone();
    advance(&config, &assessment, &mut next, &actors, 1);
    assert!(
        next.last_trace.unwrap()["self_leave"]["a"]["reason"]
            .as_str()
            .unwrap()
            .contains("2 min")
    );
}

#[test]
fn an_unanswered_request_from_a_partner_keeps_her() {
    let (config, mut assessment, state, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    assessment.pending_requests = vec![
        PendingRequest {
            from: "a".into(),
            to: "b".into(),
            request: "swap roles".into(),
            turn: 2,
        },
        PendingRequest {
            from: "b".into(),
            to: "a".into(),
            request: "hand over the rope".into(),
            turn: 2,
        },
    ];
    for seed in 0..100 {
        let mut next = state.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        assert_eq!(
            next.topology.adjustments[0].action,
            AdjustmentAction::Unchanged
        );
    }
}

#[test]
fn npcs_with_the_player_can_be_sought_out_but_never_leave() {
    let (config, assessment, mut initial, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    let both = || {
        vec![
            structure(Kind::Dyadic, &["a", "player"], 1),
            structure(Kind::Dyadic, &["b", "c"], 1),
        ]
    };
    initial.topology = chain(vec![both(), both()], &["a", "b", "c", "player"]);
    let mut sought = false;
    for seed in 0..200 {
        let mut next = initial.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        for adjustment in &next.topology.adjustments {
            assert_ne!(adjustment.actor().map(String::as_str), Some("a"));
            sought |= adjustment.counterpart().map(String::as_str) == Some("a");
        }
    }
    assert!(sought);
}

#[test]
fn partners_in_young_activities_are_drawn_less_often() {
    let (mut config, mut assessment, mut initial, mut actors) = fixture(Kind::Dyadic, &["a", "b"]);
    actors.push("d".into());
    config.facets_mut()[0].characters = actors.clone();
    assessment.eligibility.push(Eligibility {
        actor: "d".into(),
        available: true,
        exclusions: vec![],
        active_facets: vec![],
        present: true,
    });
    // a–b began long ago and ends; c started with the player two minutes ago; d is free.
    let ab = || structure(Kind::Dyadic, &["a", "b"], 1);
    initial.topology = chain_from(
        vec![
            vec![ab()],
            vec![ab(), structure(Kind::Dyadic, &["c", "player"], 2)],
        ],
        &["a", "b", "c", "d", "player"],
        &[LONG_AGO, "2026-10-04T09:58:00Z"],
    );
    let mut counts = BTreeMap::<String, usize>::new();
    for seed in 0..1000 {
        let mut next = initial.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        let adjustment = &next.topology.adjustments[0];
        if matches!(adjustment.action, AdjustmentAction::Rewire { .. }) {
            *counts
                .entry(adjustment.counterpart().cloned().unwrap())
                .or_default() += 1;
        }
    }
    let busy = counts.get("c").copied().unwrap_or(0);
    let free = counts["d"];
    assert!(busy > 0);
    assert!(free > 4 * busy);
}

#[test]
fn ordinary_draw_prefers_counterparts_who_are_free() {
    let (mut config, assessment, mut initial, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    config.facets_mut()[0].profiles = default_profiles()
        .into_iter()
        .filter(|p| p.scale == Scale::SingleBeat)
        .map(|mut p| {
            p.required = true;
            p
        })
        .collect();
    // b has just started talking with the player: no repetition, so only the ordinary draw runs.
    initial.topology = chain_from(
        vec![vec![], vec![structure(Kind::Dyadic, &["b", "player"], 2)]],
        &["a", "b", "c", "player"],
        &[LONG_AGO, "2026-10-04T09:58:00Z"],
    );
    initial.pressure = 100.0;
    initial.cooldown_remaining = 0;
    let mut counts = BTreeMap::<String, usize>::new();
    for seed in 0..2000 {
        let mut next = initial.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        for s in next.directions().flat_map(|d| &d.core.selections) {
            if s.actor == "a"
                && let Some(name) = s.realization.counterpart()
            {
                *counts.entry(name.clone()).or_default() += 1;
            }
        }
    }
    assert!(counts.get("b").copied().unwrap_or(0) > 0);
    assert!(counts["c"] > 4 * counts["b"]);
}

#[test]
fn asleep_npcs_are_approached_at_the_floor_but_never_act_and_absent_ones_are_never_drawn() {
    let (mut config, mut assessment, mut initial, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    config.facets_mut()[0].profiles = default_profiles()
        .into_iter()
        .filter(|p| p.scale == Scale::SingleBeat)
        .map(|mut p| {
            p.required = true;
            p
        })
        .collect();
    initial.topology = chain(vec![vec![], vec![]], &["a", "b", "c", "player"]);
    initial.pressure = 100.0;
    initial.cooldown_remaining = 0;
    // b is asleep in the room; c is elsewhere.
    assessment.eligibility[1].available = false;
    assessment.eligibility[2].available = false;
    assessment.eligibility[2].present = false;
    let mut counts = BTreeMap::<String, usize>::new();
    for seed in 0..1000 {
        let mut next = initial.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        for s in next.directions().flat_map(|d| &d.core.selections) {
            assert_eq!(s.actor, "a");
            *counts
                .entry(s.realization.counterpart().cloned().unwrap())
                .or_default() += 1;
        }
    }
    assert!(counts["b"] > 0);
    assert!(!counts.contains_key("c"));
}

#[test]
fn npcs_not_ready_to_turn_from_their_activity_are_never_cast() {
    let (mut config, assessment, mut initial, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    config.facets_mut()[0].profiles = default_profiles()
        .into_iter()
        .filter(|p| p.scale == Scale::SingleBeat)
        .map(|mut p| {
            p.required = true;
            p
        })
        .collect();
    *config.cast_size_weights_mut() = [1, 0, 0];
    // a and b just started playing; c holds a direction but is free of activities.
    initial.topology = chain_from(
        vec![vec![], vec![structure(Kind::Dyadic, &["a", "b"], 2)]],
        &["a", "b", "c", "player"],
        &[LONG_AGO, "2026-10-04T09:59:00Z"],
    );
    initial.pressure = 100.0;
    initial.cooldown_remaining = 0;
    for seed in 0..300 {
        let mut next = initial.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        for d in next.directions().filter(|d| d.core.created_turn == 3) {
            for s in &d.core.selections {
                // Someone not ready to turn from her activity is never cast.
                assert!(
                    next.last_trace.as_ref().unwrap()["self_leave"][&s.actor]["turn_away"]
                        .as_bool()
                        .unwrap()
                );
            }
        }
        // Nobody belongs to two live directions.
        let occupancy_holders: Vec<_> = next
            .directions()
            .flat_map(|d| &d.core.selections)
            .map(|s| s.actor.clone())
            .collect();
        let unique: std::collections::BTreeSet<_> = occupancy_holders.iter().collect();
        assert_eq!(unique.len(), occupancy_holders.len());
    }
}

#[test]
fn npcs_with_the_player_stay_until_the_activity_outlasts_its_longest() {
    let (config, assessment, mut initial, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    let reason = |state: &DramaState| {
        let mut next = state.clone();
        advance(&config, &assessment, &mut next, &actors, 0);
        next.last_trace.unwrap()["self_leave"]["a"]["reason"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let with_player = || vec![structure(Kind::Dyadic, &["a", "player"], 1)];
    // Few minutes to a quarter hour, five minutes in: she stays with the player.
    initial.topology = chain_from(
        vec![with_player(), with_player()],
        &["a", "b", "c", "player"],
        &["2026-10-04T09:55:00Z", "2026-10-04T09:57:00Z"],
    );
    assert!(reason(&initial).contains("with the player"));
    // Hours past its longest plausible length, she may turn away like anyone else.
    initial.topology = chain(
        vec![with_player(), with_player()],
        &["a", "b", "c", "player"],
    );
    assert!(!reason(&initial).contains("with the player"));
}

#[test]
fn a_scene_too_young_to_leave_keeps_counterparts_inside_it() {
    let (mut config, assessment, mut initial, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    *config.cast_size_weights_mut() = [1, 0, 0];
    initial.pressure = 100.0;
    initial.cooldown_remaining = 0;
    let breakfast = |start: &str| {
        chain_scenes(
            vec![
                (vec![], vec![]),
                (
                    vec![],
                    vec![scene(
                        "breakfast",
                        &["a", "b"],
                        None,
                        (Span::QuarterHour, Span::Hour),
                    )],
                ),
            ],
            &["a", "b", "c", "player"],
            &[LONG_AGO, start],
        )
    };
    let draw = |state: &DramaState| {
        let mut seen = BTreeMap::<(String, Option<String>, bool), usize>::new();
        for seed in 0..600 {
            let mut next = state.clone();
            advance(&config, &assessment, &mut next, &actors, seed);
            for s in next.directions().flat_map(|d| &d.core.selections) {
                *seen
                    .entry((
                        s.actor.clone(),
                        s.realization.counterpart().cloned(),
                        s.stays_in.is_some(),
                    ))
                    .or_default() += 1;
            }
        }
        seen
    };
    // Three minutes into breakfast: a and b turn only to each other or act alone, in place.
    initial.topology = breakfast("2026-10-04T09:57:00Z");
    let young = draw(&initial);
    for (actor, counterpart, stays) in young.keys() {
        if actor == "c" {
            assert!(!stays);
        } else {
            assert!(stays);
            assert!(counterpart.as_deref().is_none_or(|c| c == "a" || c == "b"));
        }
    }
    assert!(young.keys().any(|(a, _, _)| a != "c"));
    // Hours later the table may be left: counterparts outside it appear and nobody is held.
    initial.topology = breakfast(LONG_AGO);
    let old = draw(&initial);
    assert!(old.keys().all(|(_, _, stays)| !stays));
    assert!(
        old.keys()
            .any(|(a, c, _)| a != "c" && c.as_deref().is_some_and(|c| c == "c" || c == "player"))
    );
}
