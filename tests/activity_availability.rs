#![allow(clippy::float_cmp)]
#[path = "support/planning.rs"]
mod planning_test_support;
#[path = "activity/support.rs"]
mod support;
use nekos::components::planning::drama::DramaState;
use nekos::components::planning::drama::activity::Span;
use nekos::components::planning::drama::realization::Scale;
use std::collections::BTreeMap;
use support::{
    LONG_AGO, activity, advance, chain, chain_from, chain_scenes, default_profiles, fixture, scene,
};

#[test]
fn ordinary_draw_prefers_counterparts_who_are_free() {
    let (mut config, assessment, mut initial, actors) = fixture(&["a", "b"]);
    config.facets_mut()[0].profiles = default_profiles()
        .into_iter()
        .filter(|p| p.scale == Scale::SingleBeat)
        .map(|mut p| {
            p.required = true;
            p
        })
        .collect();
    // b has just started talking with the player: no repetition, so only the ordinary draw runs.
    initial.activities = chain_from(
        vec![vec![], vec![activity(&["b", "player"], 2)]],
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
                && let Some(name) = s.counterpart()
            {
                *counts.entry(name.to_owned()).or_default() += 1;
            }
        }
    }
    assert!(counts.get("b").copied().unwrap_or(0) > 0);
    assert!(counts["c"] > 4 * counts["b"]);
}

#[test]
fn asleep_npcs_are_approached_at_the_floor_but_never_act_and_absent_ones_are_never_drawn() {
    let (mut config, mut assessment, mut initial, actors) = fixture(&["a", "b"]);
    config.facets_mut()[0].profiles = default_profiles()
        .into_iter()
        .filter(|p| p.scale == Scale::SingleBeat)
        .map(|mut p| {
            p.required = true;
            p
        })
        .collect();
    initial.activities = chain(vec![vec![], vec![]], &["a", "b", "c", "player"]);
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
                .entry(s.counterpart().unwrap().to_owned())
                .or_default() += 1;
        }
    }
    assert!(counts["b"] > 0);
    assert!(!counts.contains_key("c"));
}

#[test]
fn npcs_not_ready_to_turn_from_their_activity_are_never_cast() {
    let (mut config, assessment, mut initial, actors) = fixture(&["a", "b"]);
    config.facets_mut()[0].profiles = default_profiles()
        .into_iter()
        .filter(|p| p.scale == Scale::SingleBeat)
        .map(|mut p| {
            p.required = true;
            p
        })
        .collect();
    *config.cast_size_weights_mut() = nekos::components::planning::CastSizeWeights {
        single: 1,
        pair: 0,
        trio: 0,
    };
    // a and b just started playing; c holds a direction but is free of activities.
    initial.activities = chain_from(
        vec![vec![], vec![activity(&["a", "b"], 2)]],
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
                    next.last_trace.as_ref().unwrap()["draw_departure_permissions"][&s.actor]["turn_away"]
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
fn sharing_breakfast_with_the_player_does_not_hold_everyone_in_a_direct_interaction() {
    let (config, assessment, mut initial, actors) = fixture(&["a", "b"]);
    let breakfast = || {
        scene(
            "eating breakfast in the same room",
            &["a", "b", "c", "player"],
            None,
            (Span::QuarterHour, Span::Hour),
        )
    };
    initial.activities = chain_scenes(
        vec![(vec![], vec![]), (vec![], vec![breakfast()])],
        &["a", "b", "c", "player"],
        &[LONG_AGO, "2026-10-04T09:59:00Z"],
    );
    initial.pressure = 100.0;
    initial.cooldown_remaining = 0;
    let mut next = initial.clone();
    advance(&config, &assessment, &mut next, &actors, 0);
    let trace = next.last_trace.as_ref().unwrap();
    for actor in &actors {
        // Breakfast constrains leaving the room, not initiating another interaction.
        assert_eq!(trace["draw_departure_permissions"][actor]["turn_away"], true);
        assert_eq!(trace["draw_departure_permissions"][actor]["leave_scene"], false);
    }
    assert!(next.directions().any(|d| d.core.created_turn == 3));

    // Actual feeding during breakfast still holds precisely its direct participant.
    initial.activities = chain_scenes(
        vec![
            (vec![], vec![]),
            (vec![activity(&["a", "player"], 2)], vec![breakfast()]),
        ],
        &["a", "b", "c", "player"],
        &[LONG_AGO, "2026-10-04T09:59:00Z"],
    );
    advance(&config, &assessment, &mut initial, &actors, 0);
    let trace = initial.last_trace.as_ref().unwrap();
    assert_eq!(trace["draw_departure_permissions"]["a"]["turn_away"], false);
    assert!(
        trace["draw_departure_permissions"]["a"]["reason"]
            .as_str()
            .unwrap()
            .contains("leave chance 0‰")
    );
    for actor in ["b", "c"] {
        assert_eq!(trace["draw_departure_permissions"][actor]["turn_away"], true);
    }
}

#[test]
fn player_activities_can_release_before_the_longest_but_more_slowly() {
    let (config, assessment, mut initial, actors) = fixture(&["a", "b"]);
    let count = |state: &DramaState| {
        (0..300)
            .filter(|seed| {
                let mut next = state.clone();
                advance(&config, &assessment, &mut next, &actors, *seed);
                next.last_trace.unwrap()["draw_departure_permissions"]["a"]["turn_away"] == true
            })
            .count()
    };
    let build = |partner: &str| {
        chain_from(
            vec![
                vec![activity(&["a", partner], 1)],
                vec![activity(&["a", partner], 2)],
            ],
            &["a", "b", "c", "player"],
            &["2026-10-04T09:55:00Z", "2026-10-04T09:57:00Z"],
        )
    };
    initial.activities = build("player");
    let player_count = count(&initial);
    initial.activities = build("b");
    let ordinary_count = count(&initial);
    assert!(player_count > 0 && player_count < ordinary_count);
    assert!(ordinary_count < 300);
    initial.activities = chain(
        vec![
            vec![activity(&["a", "player"], 1)],
            vec![activity(&["a", "player"], 2)],
        ],
        &["a", "b", "c", "player"],
    );
    assert_eq!(count(&initial), 300);
}

#[test]
fn a_scene_too_young_to_leave_keeps_counterparts_inside_it() {
    let (mut config, assessment, mut initial, actors) = fixture(&["a", "b"]);
    *config.cast_size_weights_mut() = nekos::components::planning::CastSizeWeights {
        single: 1,
        pair: 0,
        trio: 0,
    };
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
                        s.counterpart().map(str::to_owned),
                        s.stays_in.is_some(),
                    ))
                    .or_default() += 1;
            }
        }
        seen
    };
    // Three minutes into breakfast: a and b turn only to each other or act alone, in place.
    initial.activities = breakfast("2026-10-04T09:57:00Z");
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
    initial.activities = breakfast(LONG_AGO);
    let old = draw(&initial);
    assert!(old.keys().all(|(_, _, stays)| !stays));
    assert!(
        old.keys()
            .any(|(a, c, _)| a != "c" && c.as_deref().is_some_and(|c| c == "c" || c == "player"))
    );
}

#[test]
fn activity_time_and_unanswered_requests_hold_initiators_without_changing_facts() {
    use nekos::components::planning::drama::activity::PendingRequest;
    let (config, mut assessment, mut state, actors) = fixture(&["a", "b"]);
    state.activities = chain_from(
        vec![vec![], vec![activity(&["a", "b"], 2)]],
        &["a", "b", "c", "player"],
        &[LONG_AGO, "2026-10-04T09:59:00Z"],
    );
    let facts = assessment.eligibility.clone();
    advance(&config, &assessment, &mut state, &actors, 0);
    assert_eq!(
        state.last_trace.as_ref().unwrap()["draw_departure_permissions"]["a"]["turn_away"],
        false
    );
    assert_eq!(assessment.eligibility, facts);
    let (_, _, mut old, _) = fixture(&["a", "b"]);
    assessment.pending_requests = vec![PendingRequest {
        from: "a".into(),
        to: "b".into(),
        request: "hand over the rope".into(),
        turn: 2,
    }];
    advance(&config, &assessment, &mut old, &actors, 0);
    assert_eq!(
        old.last_trace.as_ref().unwrap()["draw_departure_permissions"]["a"]["turn_away"],
        true
    );
    assert_eq!(
        old.last_trace.as_ref().unwrap()["draw_departure_permissions"]["b"]["turn_away"],
        false
    );
    assert!(
        old.last_trace.as_ref().unwrap()["draw_departure_permissions"]["b"]["reason"]
            .as_str()
            .unwrap()
            .contains("owes a an answer")
    );
    let projection =
        serde_json::to_value(old.writer_projection(3, config.writer_contracts())).unwrap();
    assert!(projection.get("topology_adjustments").is_none());
    assert!(projection.get("omitted_actors").is_none());
}
