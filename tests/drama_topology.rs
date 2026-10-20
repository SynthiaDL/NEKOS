#![allow(clippy::float_cmp)]
use nekos::domain::drama::{events::Citation, realization::*, topology::*, *};
use std::collections::BTreeMap;
fn structure(kind: Kind, names: &[&str], _turn: usize) -> Structure {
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
/// Draws in these tests happen at 10:00; fixture activities began hours earlier, so they
/// may be left freely unless a test stamps a more recent start.
const DRAW_AT: &str = "2026-10-04T10:00:00Z";
const LONG_AGO: &str = "2026-10-04T06:00:00Z";
fn history(first: Vec<Structure>, second: Vec<Structure>) -> State {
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
#[test]
fn distinct_matters_preserve_local_pairs_and_repeat_each_relation_once() {
    let tea = structure(Kind::Dyadic, &["a", "player"], 1);
    let mut praise = tea.clone();
    praise.matter = "请求夸奖".into();
    let petting = structure(Kind::Dyadic, &["b", "player"], 1);
    let comment = structure(Kind::ObserverComment, &["c"], 1);
    let interactions = vec![tea, praise, petting, comment];
    let state = history(interactions.clone(), interactions);
    assert_eq!(state.turns[1].structures.len(), 4);
    let repeated = state.repeated();
    assert_eq!(repeated.len(), 3);
    assert!(repeated.keys().all(|k| k.kind != Kind::Group));
    assert_eq!(
        repeated.keys().filter(|k| k.kind == Kind::Dyadic).count(),
        2
    );
}

#[test]
fn historical_quote_snapshots_load_but_serialize_as_matter() {
    let old = serde_json::json!({"kind":"dyadic","participants":["a","b"],"initiators":["a"],"quote":"递茶关照"});
    assert!(serde_json::from_value::<Structure>(old.clone()).is_err());
    let mut world = serde_json::to_value(nekos::domain::world::WorldState::default()).unwrap();
    world["drama"]["topology"]["turns"] =
        serde_json::json!([{"turn":1,"structures":[old],"scenes":[]}]);
    let record = nekos::domain::world::WorldState::decode(&world.to_string())
        .unwrap()
        .drama
        .unwrap()
        .topology
        .turns
        .remove(0)
        .structures
        .remove(0);
    assert_eq!(record.matter, "递茶关照");
    let saved = serde_json::to_value(record).unwrap();
    assert_eq!(saved["matter"], "递茶关照");
    assert!(saved.get("quote").is_none());
}
#[test]
fn two_consecutive_turns_compare_category_and_unordered_participants() {
    let first = structure(Kind::Dyadic, &["a", "b"], 1);
    let second = structure(Kind::Dyadic, &["b", "a"], 2);
    let state = history(vec![first], vec![second]);
    assert_eq!(state.repeated().len(), 1);
    let changed = history(
        vec![structure(Kind::Dyadic, &["a", "b"], 1)],
        vec![structure(Kind::Group, &["a", "b", "c"], 2)],
    );
    assert!(changed.repeated().is_empty());
    let changed = history(
        vec![structure(Kind::Dyadic, &["a", "b"], 1)],
        vec![structure(Kind::Dyadic, &["a", "c"], 2)],
    );
    assert!(changed.repeated().is_empty());
    let mut interrupted = history(vec![structure(Kind::Dyadic, &["a", "b"], 1)], vec![]);
    interrupted
        .refresh(
            &[Turn {
                turn: 3,
                scenes: vec![],
                structures: vec![structure(Kind::Dyadic, &["a", "b"], 3)],
            }],
            &[
                (1, "committed".into()),
                (2, "committed".into()),
                (3, "committed".into()),
            ],
            &["a".into(), "b".into()],
        )
        .unwrap();
    assert!(interrupted.repeated().is_empty());
}
#[test]
fn parallel_breakfast_comments_and_connected_queue_have_distinct_keys() {
    let comments = |turn| {
        ["a", "b", "c"]
            .iter()
            .map(|a| structure(Kind::IndependentEnvironment, &[a], turn))
            .collect()
    };
    assert_eq!(history(comments(1), comments(2)).repeated().len(), 3);
    assert_eq!(
        history(
            vec![structure(Kind::Group, &["a", "b", "c"], 1)],
            vec![structure(Kind::Group, &["a", "b", "c"], 2)]
        )
        .repeated()
        .len(),
        1
    );
    assert!(
        history(
            vec![structure(Kind::ObserverComment, &["a"], 1)],
            vec![structure(Kind::Dyadic, &["a", "b"], 2)]
        )
        .repeated()
        .is_empty()
    );
    // A sleeping actor has no structure, so cannot become a repetition candidate.
    assert!(
        !history(vec![], vec![])
            .repeated()
            .keys()
            .any(|k| k.participants.contains(&"c".into()))
    );
}
#[test]
fn topology_validation_is_atomic_and_retains_eight_turns() {
    let mut state = State::default();
    let names = vec!["a".into(), "b".into(), "c".into()];
    let mut malformed = structure(Kind::Group, &["a", "b", "c"], 1);
    malformed.participants.pop();
    assert!(
        state
            .refresh(
                &[Turn {
                    turn: 1,
                    scenes: vec![],
                    structures: vec![malformed]
                }],
                &[(1, "committed".into())],
                &names
            )
            .is_err()
    );
    assert_eq!(state, State::default());
    let mut bad = structure(Kind::Dyadic, &["a", "b"], 1);
    bad.matter = "  ".into();
    assert!(
        state
            .refresh(
                &[Turn {
                    turn: 1,
                    scenes: vec![],
                    structures: vec![bad]
                }],
                &[(1, "committed".into())],
                &names
            )
            .is_err()
    );
    let solo = structure(Kind::IndependentEnvironment, &["a"], 1);
    assert!(
        state
            .refresh(
                &[Turn {
                    turn: 1,
                    scenes: vec![],
                    structures: vec![solo.clone(), solo]
                }],
                &[(1, "committed".into())],
                &names
            )
            .is_err()
    );
    let committed: Vec<_> = (1..=10).map(|t| (t, "committed".into())).collect();
    state
        .refresh(
            &(1..=10)
                .map(|turn| Turn {
                    turn,
                    scenes: vec![],
                    structures: vec![],
                })
                .collect::<Vec<_>>(),
            &committed,
            &names,
        )
        .unwrap();
    assert_eq!(state.turns.len(), 8);
    assert_eq!(state.turns[0].turn, 3);
    assert_eq!(state.through, 10);
    assert!(
        state
            .refresh(
                &[Turn {
                    turn: 10,
                    scenes: vec![],
                    structures: vec![]
                }],
                &committed,
                &names
            )
            .is_err()
    );
}
fn fixture(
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
        history_window: 8,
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
fn advance(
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
#[test]
fn forced_schedule_bypasses_persona_readiness_and_cooldown_and_draws_uniformly() {
    let (config, assessment, state, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    let mut counts = [0; 2];
    let mut actors_drawn = [0; 2];
    for seed in 0..1000 {
        let mut next = state.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        let a = &next.topology.adjustments[0];
        actors_drawn[usize::from(a.actor.as_deref() == Some("b"))] += 1;
        match a.action.unwrap() {
            Action::Omit => {
                counts[0] += 1;
                assert!(next.directions.is_empty());
            }
            Action::Rewire => {
                counts[1] += 1;
                let mut participants =
                    vec![a.actor.clone().unwrap(), a.counterpart.clone().unwrap()];
                participants.sort();
                assert!(!state.topology.repeated().contains_key(&Key {
                    kind: Kind::Dyadic,
                    participants,
                    initiators: a.target_initiators.clone(),
                }));
                assert_eq!(a.target_initiators, vec![a.actor.clone().unwrap()]);
                assert!(next.directions[0].topology_allocation);
                assert_eq!(next.history.len(), 1);
                assert_eq!(next.cooldown_remaining, 2);
            }
            Action::Pair => unreachable!("no bystanders share a scene"),
        }
        assert_eq!(next.pressure, 7.0);
    }
    assert!(counts.iter().all(|n| (430..570).contains(n)));
    assert!(actors_drawn.iter().all(|n| (430..570).contains(n)));
}
#[test]
fn protected_and_required_actors_are_completely_exempt_and_illegal_rewire_omits() {
    let (mut config, mut assessment, state, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    config.facets[0].planner_interruptible = false;
    assessment.eligibility[0].active_facets = vec![ActiveFacet {
        facet_id: "play".into(),
        evidence: vec![Citation { turn: 2 }],
    }];
    assessment.required_actors = vec![RequiredActor {
        actor: "b".into(),
        reason: "player asks b a direct question".into(),
    }];
    let mut next = state.clone();
    advance(&config, &assessment, &mut next, &actors, 1);
    assert_eq!(next.topology.adjustments[0].action, None);
    assert_eq!(next.topology.omitted().len(), 0);
    assessment.required_actors.clear();
    assessment.eligibility[2].available = false;
    assessment.eligibility[2].present = false;
    // No allowed new counterpart: a is protected, c unavailable, player isn't a profile target.
    for seed in 0..100 {
        let mut next = state.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        assert_eq!(next.topology.adjustments[0].actor.as_deref(), Some("b"));
        assert_eq!(next.topology.adjustments[0].action, Some(Action::Omit));
    }
}
#[test]
fn overlapping_structures_share_one_action_and_omit_never_mutates_world_facts() {
    let (config, mut assessment, mut state, actors) = fixture(Kind::IndependentEnvironment, &["a"]);
    state.topology = history(
        vec![
            structure(Kind::IndependentEnvironment, &["a"], 1),
            structure(Kind::ObserverComment, &["a"], 1),
        ],
        vec![
            structure(Kind::IndependentEnvironment, &["a"], 2),
            structure(Kind::ObserverComment, &["a"], 2),
        ],
    );
    assessment.eligibility[1].available = false;
    assessment.eligibility[2].available = false;
    let creative = state.creative.clone();
    advance(&config, &assessment, &mut state, &actors, 10);
    assert_eq!(state.topology.adjustments.len(), 2);
    assert!(
        state
            .topology
            .adjustments
            .iter()
            .all(|a| a.action == Some(Action::Omit))
    );
    assert_eq!(state.topology.omitted().len(), 1);
    assert_eq!(state.creative, creative);
    assert!(state.history.is_empty());
    assert_eq!(
        serde_json::to_value(state.writer_projection(3)).unwrap()["omitted_actors"],
        serde_json::json!(["a"])
    );
}
#[test]
fn multi_beat_rewire_waits_for_opening_and_failed_opening_falls_back_without_consuming() {
    let (mut config, assessment, state, actors) = fixture(Kind::IndependentEnvironment, &["a"]);
    config.facets[0].impact = Impact::MultiBeatOnly;
    config.facets[0].profiles = default_profiles()
        .into_iter()
        .filter(|p| p.scale == Scale::MultiBeat)
        .collect();
    let mut next = (0..100)
        .find_map(|seed| {
            let mut next = state.clone();
            advance(&config, &assessment, &mut next, &actors, seed);
            next.pending_allocation.is_some().then_some(next)
        })
        .unwrap();
    let retry = next.clone();
    assert!(next.history.is_empty());
    next.accept_opening(None, &config, 3);
    assert_eq!(next.topology.adjustments[0].action, Some(Action::Omit));
    assert!(next.history.is_empty());
    assert_eq!(next.pressure, 7.0);
    assert_eq!(next.cooldown_remaining, 2);
    let mut accepted = retry;
    accepted.accept_opening(
        Some(nekos::domain::drama::events::Opening {
            beginning: "start".into(),
            new_details: vec![],
            actors: vec!["a".into(), "b".into()],
            selection_actors: vec!["a".into()],
            unresolved: "next step".into(),
        }),
        &config,
        3,
    );
    assert_eq!(accepted.history.len(), 1);
    assert!(accepted.directions[0].opening.is_some());
    assert_eq!(accepted.pressure, 7.0);
    assert_eq!(accepted.cooldown_remaining, 2);
}

#[test]
fn reserved_partners_cannot_be_omitted_and_also_leave_their_repeated_solo_structure() {
    let (config, assessment, mut initial, actors) = fixture(Kind::IndependentEnvironment, &["a"]);
    let solos = |turn| {
        ["a", "b", "c"]
            .iter()
            .map(|a| structure(Kind::IndependentEnvironment, &[a], turn))
            .collect()
    };
    initial.topology = history(solos(1), solos(2));
    for seed in 0..100 {
        let mut state = initial.clone();
        advance(&config, &assessment, &mut state, &actors, seed);
        assert_eq!(state.topology.adjustments.len(), 3);
        let omitted = state.topology.omitted();
        for adjustment in &state.topology.adjustments {
            assert!(adjustment.action.is_some());
            if let Some(counterpart) = &adjustment.counterpart {
                assert!(!omitted.contains(counterpart));
            }
        }
    }
}

#[test]
fn initiator_roles_change_identity_but_topics_and_order_do_not() {
    let first = structure(Kind::Dyadic, &["a", "b"], 1);
    let mut next = first.clone();
    next.participants.reverse();
    next.matter = "a different topic".into();
    assert_eq!(
        history(vec![first.clone()], vec![next.clone()])
            .repeated()
            .len(),
        1
    );
    next.initiators = vec!["b".into()];
    assert!(
        history(vec![first.clone()], vec![next])
            .repeated()
            .is_empty()
    );
    let mut both = first;
    both.initiators = vec!["a".into(), "b".into()];
    let mut reordered = both.clone();
    reordered.initiators.reverse();
    assert_eq!(history(vec![both], vec![reordered]).repeated().len(), 1);
}

#[test]
fn initiators_are_required_unique_participants_and_validation_is_atomic() {
    for initiators in [vec![], vec!["c".into()], vec!["a".into(), "a".into()]] {
        let mut bad = structure(Kind::Dyadic, &["a", "b"], 1);
        bad.initiators = initiators;
        let mut state = State::default();
        assert!(
            state
                .refresh(
                    &[Turn {
                        turn: 1,
                        scenes: vec![],
                        structures: vec![bad]
                    }],
                    &[(1, "committed".into())],
                    &["a".into(), "b".into(), "c".into()]
                )
                .is_err()
        );
        assert_eq!(state, State::default());
    }
    assert!(
        serde_json::from_value::<Structure>(serde_json::json!({
            "kind":"dyadic", "participants":["a","b"], "matter":"legacy"
        }))
        .is_err()
    );
}

#[test]
fn rewire_can_reverse_roles_with_same_partner_when_no_new_partner_exists() {
    let (config, mut assessment, state, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    let c = assessment
        .eligibility
        .iter_mut()
        .find(|e| e.actor == "c")
        .unwrap();
    c.available = false;
    c.present = false;
    let mut found = false;
    for seed in 0..100 {
        let mut next = state.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        let adjustment = &next.topology.adjustments[0];
        if adjustment.action == Some(Action::Rewire) {
            assert_eq!(adjustment.actor.as_deref(), Some("b"));
            assert_eq!(adjustment.counterpart.as_deref(), Some("a"));
            assert_eq!(adjustment.target_initiators, vec!["b".to_string()]);
            found = true;
        }
    }
    assert!(found);
}

#[test]
fn coupled_topology_rewire_cannot_escape_single_beat_subset() {
    let (mut config, assessment, mut state, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    config.intervention.activity_coupling.enabled = true;
    config.intervention.activity_coupling.verbal_facets = vec!["play".into()];
    config.facets[0].profiles = default_profiles();
    state.activity_coupling = Some(ActivityCoupling {
        current_step: "共同操作".into(),
        strong_coupling: true,
    });
    let mut saw_rewire = false;
    for seed in 0..100 {
        let mut next = state.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        assert!(next.pending_allocation.is_none());
        if next
            .topology
            .adjustments
            .iter()
            .any(|a| a.action == Some(Action::Rewire))
        {
            saw_rewire = true;
            assert!(
                next.directions[0]
                    .episode
                    .selections
                    .iter()
                    .all(|s| s.realization.scale == Scale::SingleBeat)
            );
        }
    }
    assert!(saw_rewire);
    config.intervention.activity_coupling.verbal_facets.clear();
    for seed in 0..30 {
        let mut next = state.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        assert!(next.directions.is_empty());
        assert!(next.pending_allocation.is_none());
        assert!(
            next.topology
                .adjustments
                .iter()
                .all(|a| a.action != Some(Action::Rewire))
        );
    }
}

fn chain(batches: Vec<Vec<Structure>>, names: &[&str]) -> State {
    chain_from(batches, names, &[])
}
/// `starts[i]` is when turn i+1 began; missing entries began long ago.
fn chain_from(batches: Vec<Vec<Structure>>, names: &[&str], starts: &[&str]) -> State {
    chain_scenes(
        batches.into_iter().map(|b| (b, vec![])).collect(),
        names,
        starts,
    )
}
fn chain_scenes(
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
fn scene(matter: &str, names: &[&str], continues: Option<usize>, range: (Span, Span)) -> Scene {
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

#[test]
fn runs_count_consecutive_turns_regardless_of_initiator() {
    let names = ["a", "b", "c"];
    let ab = structure(Kind::Dyadic, &["a", "b"], 1);
    let mut ba = ab.clone();
    ba.initiators = vec!["b".into()];
    let state = chain(
        vec![vec![ab.clone()], vec![ba.clone()], vec![ab.clone()]],
        &names,
    );
    assert_eq!(state.runs()[&ab.key()], 3);
    let broken = chain(vec![vec![ab.clone()], vec![], vec![ab.clone()]], &names);
    assert_eq!(broken.runs()[&ab.key()], 1);
    let regrouped = chain(
        vec![
            vec![ab.clone()],
            vec![structure(Kind::Group, &["a", "b", "c"], 2)],
            vec![ab.clone()],
        ],
        &names,
    );
    assert_eq!(regrouped.runs()[&ab.key()], 1);
}

#[test]
fn leaving_follows_activity_time_not_turn_count() {
    let (config, assessment, mut initial, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    let broken = |state: &InterventionState| {
        (0..1000)
            .filter(|seed| {
                let mut next = state.clone();
                advance(&config, &assessment, &mut next, &actors, *seed);
                next.topology.adjustments[0].action.is_some()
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
        assert_eq!(next.topology.adjustments[0].action, None);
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
            assert_ne!(adjustment.actor.as_deref(), Some("a"));
            sought |= adjustment.counterpart.as_deref() == Some("a");
        }
    }
    assert!(sought);
}

#[test]
fn partners_in_young_activities_are_drawn_less_often() {
    let (mut config, mut assessment, mut initial, mut actors) = fixture(Kind::Dyadic, &["a", "b"]);
    actors.push("d".into());
    config.facets[0].characters = actors.clone();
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
        if adjustment.action == Some(Action::Rewire) {
            *counts
                .entry(adjustment.counterpart.clone().unwrap())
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
    config.facets[0].profiles = default_profiles()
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
        for s in next.directions().flat_map(|d| &d.episode.selections) {
            if s.actor == "a"
                && let Some(name) = &s.realization.counterpart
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
    config.facets[0].profiles = default_profiles()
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
        for s in next.directions().flat_map(|d| &d.episode.selections) {
            assert_eq!(s.actor, "a");
            *counts
                .entry(s.realization.counterpart.clone().unwrap())
                .or_default() += 1;
        }
    }
    assert!(counts["b"] > 0);
    assert!(!counts.contains_key("c"));
}

#[test]
fn npcs_not_ready_to_turn_from_their_activity_are_never_cast() {
    let (mut config, assessment, mut initial, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    config.facets[0].profiles = default_profiles()
        .into_iter()
        .filter(|p| p.scale == Scale::SingleBeat)
        .map(|mut p| {
            p.required = true;
            p
        })
        .collect();
    config.cast_weights = [1, 0, 0];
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
        for d in next.directions().filter(|d| d.episode.created_turn == 3) {
            for s in &d.episode.selections {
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
            .flat_map(|d| &d.episode.selections)
            .map(|s| s.actor.clone())
            .collect();
        let unique: std::collections::BTreeSet<_> = occupancy_holders.iter().collect();
        assert_eq!(unique.len(), occupancy_holders.len());
    }
}

#[test]
fn activity_estimates_are_kept_from_the_start_unless_a_duration_is_stated() {
    let names = ["a", "b", "c", "player"];
    let range = |shortest, longest| Estimate { shortest, longest };
    let with = |shortest, longest, basis| {
        let mut s = structure(Kind::Dyadic, &["a", "b"], 1);
        s.shortest = Some(shortest);
        s.longest = Some(longest);
        s.duration_basis = Some(basis);
        s
    };
    let state = chain_from(
        vec![
            vec![with(
                Span::FewMinutes,
                Span::QuarterHour,
                DurationBasis::CommonSense,
            )],
            vec![with(Span::Hour, Span::Hours, DurationBasis::CommonSense)],
            vec![with(Span::HalfHour, Span::Hour, DurationBasis::Stated)],
            vec![with(Span::Hour, Span::Hours, DurationBasis::CommonSense)],
        ],
        &names,
        &["2026-10-04T09:00:00Z", "2026-10-04T09:05:00Z"],
    );
    let since = |turn: usize| state.turns[turn - 1].structures[0].since.clone().unwrap();
    let first = range(Span::FewMinutes, Span::QuarterHour);
    let stated = range(Span::HalfHour, Span::Hour);
    assert_eq!(since(2).estimate, Some(first));
    assert_eq!(since(3).estimate, Some(stated));
    assert_eq!(since(4).estimate, Some(stated));
    for turn in 1..=4 {
        assert_eq!(since(turn).turn, 1);
        assert_eq!(since(turn).at.as_deref(), Some("2026-10-04T09:00:00Z"));
    }
    // Dyads and groups must carry an ordered range; solo structures need none.
    let mut missing = structure(Kind::Dyadic, &["a", "b"], 1);
    missing.longest = None;
    assert!(
        State::default()
            .refresh(
                &[Turn {
                    turn: 1,
                    scenes: vec![],
                    structures: vec![missing]
                }],
                &[(1, "committed".into())],
                &["a".into(), "b".into()]
            )
            .is_err()
    );
}

#[test]
fn two_slot_snapshots_load_into_the_direction_list() {
    let (config, assessment, state, actors) = fixture(Kind::IndependentEnvironment, &["a"]);
    let mut direction_state = state.clone();
    direction_state.pressure = 100.0;
    direction_state.cooldown_remaining = 0;
    let drawn = (0..50)
        .find_map(|seed| {
            let mut next = direction_state.clone();
            advance(&config, &assessment, &mut next, &actors, seed);
            next.directions.first().cloned()
        })
        .unwrap();
    let mut legacy = serde_json::to_value(&state).unwrap();
    legacy["main"] = serde_json::to_value(&drawn).unwrap();
    legacy.as_object_mut().unwrap().remove("directions");
    assert!(serde_json::from_value::<InterventionState>(legacy.clone()).is_err());
    let mut world = serde_json::to_value(nekos::domain::world::WorldState::default()).unwrap();
    world["drama"] = legacy;
    let loaded = nekos::domain::world::WorldState::decode(&world.to_string())
        .unwrap()
        .drama
        .unwrap();
    assert_eq!(loaded.directions, vec![drawn]);
    let saved = serde_json::to_value(&loaded).unwrap();
    assert!(saved.get("main").is_none());
    assert_eq!(saved["directions"].as_array().unwrap().len(), 1);
}

#[test]
fn scenes_continue_by_index_and_restart_when_the_occasion_changes() {
    let names = ["a", "b", "c", "player"];
    let meal = (Span::QuarterHour, Span::Hour);
    let state = chain_scenes(
        vec![
            (
                vec![],
                vec![scene("breakfast", &["a", "b", "c"], None, meal)],
            ),
            (
                vec![],
                vec![scene("breakfast", &["a", "b", "c"], Some(0), meal)],
            ),
            (
                vec![],
                vec![
                    scene(
                        "tea",
                        &["a", "player"],
                        None,
                        (Span::FewMinutes, Span::QuarterHour),
                    ),
                    scene("breakfast", &["b", "c"], Some(0), meal),
                ],
            ),
        ],
        &names,
        &[
            "2026-10-04T09:00:00Z",
            "2026-10-04T09:05:00Z",
            "2026-10-04T09:10:00Z",
        ],
    );
    let since =
        |turn: usize, index: usize| state.turns[turn - 1].scenes[index].since.clone().unwrap();
    assert_eq!(since(2, 0).turn, 1);
    assert_eq!(since(3, 1).at.as_deref(), Some("2026-10-04T09:00:00Z"));
    // Same people moving on to another occasion start a fresh clock.
    assert_eq!(since(3, 0).turn, 3);
    assert_eq!(since(3, 0).at.as_deref(), Some("2026-10-04T09:10:00Z"));
    assert_eq!(state.scene_of("player").unwrap().matter, "tea");
    assert!(state.scene_of("nobody").is_none());

    let refresh = |scenes: Vec<Scene>| {
        let mut state = chain_scenes(
            vec![(vec![], vec![scene("breakfast", &["a", "b"], None, meal)])],
            &names,
            &[],
        );
        state.refresh(
            &[Turn {
                turn: 2,
                structures: vec![],
                scenes,
            }],
            &[(1, "committed".into()), (2, "committed".into())],
            &names.iter().map(|n| (*n).into()).collect::<Vec<_>>(),
        )
    };
    assert!(refresh(vec![scene("breakfast", &["a", "b"], Some(0), meal)]).is_ok());
    // An index past the previous turn's scenes, someone in two scenes, or a reversed range.
    assert!(refresh(vec![scene("breakfast", &["a", "b"], Some(1), meal)]).is_err());
    assert!(
        refresh(vec![
            scene("breakfast", &["a", "b"], Some(0), meal),
            scene("nap", &["b"], None, meal),
        ])
        .is_err()
    );
    assert!(
        refresh(vec![scene(
            "nap",
            &["c"],
            None,
            (Span::Hour, Span::FewMinutes)
        )])
        .is_err()
    );
    let mut reversed = structure(Kind::Dyadic, &["a", "b"], 1);
    reversed.shortest = Some(Span::Hours);
    assert!(
        State::default()
            .refresh(
                &[Turn {
                    turn: 1,
                    scenes: vec![],
                    structures: vec![reversed],
                }],
                &[(1, "committed".into())],
                &["a".into(), "b".into()],
            )
            .is_err()
    );
}

#[test]
fn single_bucket_snapshots_load_as_ranges() {
    let old = serde_json::json!({"kind":"dyadic","participants":["a","b"],"initiators":["a"],
        "matter":"queue","duration":"until_condition","duration_basis":"common_sense",
        "since":{"turn":1,"at":null,"estimate":"few_minutes"}});
    assert!(serde_json::from_value::<Structure>(old.clone()).is_err());
    let mut world = serde_json::to_value(nekos::domain::world::WorldState::default()).unwrap();
    world["drama"]["topology"]["turns"] =
        serde_json::json!([{"turn":1,"structures":[old],"scenes":[]}]);
    let record = nekos::domain::world::WorldState::decode(&world.to_string())
        .unwrap()
        .drama
        .unwrap()
        .topology
        .turns
        .remove(0)
        .structures
        .remove(0);
    assert_eq!(
        record.estimate(),
        Some(Estimate {
            shortest: Span::QuarterHour,
            longest: Span::Hour
        })
    );
    assert_eq!(
        record.since.as_ref().unwrap().estimate,
        Some(Estimate {
            shortest: Span::FewMinutes,
            longest: Span::FewMinutes
        })
    );
    let saved = serde_json::to_value(&record).unwrap();
    assert!(saved.get("duration").is_none());
    assert_eq!(saved["since"]["estimate"]["longest"], "few_minutes");
    let reloaded: Structure = serde_json::from_value(saved).unwrap();
    assert_eq!(reloaded.since, record.since);
}

#[test]
fn npcs_with_the_player_stay_until_the_activity_outlasts_its_longest() {
    let (config, assessment, mut initial, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    let reason = |state: &InterventionState| {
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
    config.cast_weights = [1, 0, 0];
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
    let draw = |state: &InterventionState| {
        let mut seen = BTreeMap::<(String, Option<String>, bool), usize>::new();
        for seed in 0..600 {
            let mut next = state.clone();
            advance(&config, &assessment, &mut next, &actors, seed);
            for s in next.directions().flat_map(|d| &d.episode.selections) {
                *seen
                    .entry((
                        s.actor.clone(),
                        s.realization.counterpart.clone(),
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

#[test]
fn lone_bystander_comments_are_paired_into_co_observation_by_probability() {
    let (mut config, assessment, mut state, actors) = fixture(Kind::Dyadic, &["a", "player"]);
    let scene = Scene {
        matter: "早餐".into(),
        participants: vec!["a".into(), "b".into(), "c".into(), "player".into()],
        shortest: Span::QuarterHour,
        longest: Span::HalfHour,
        duration_basis: DurationBasis::CommonSense,
        continues: None,
        since: None,
    };
    let comment = |name: &str| {
        let mut s = structure(Kind::ObserverComment, &[name], 2);
        s.matter = "a 给主人喂松饼".into();
        s
    };
    let latest = state.topology.turns.last_mut().unwrap();
    latest.structures.extend([comment("b"), comment("c")]);
    latest.scenes = vec![scene];
    let pairs = |config: &DramaConfig, state: &InterventionState| {
        (0..400)
            .filter_map(|seed| {
                let mut next = state.clone();
                advance(config, &assessment, &mut next, &actors, seed);
                next.topology
                    .adjustments
                    .into_iter()
                    .find(|a| a.action == Some(Action::Pair))
            })
            .collect::<Vec<_>>()
    };
    assert!(pairs(&config, &state).is_empty(), "disabled by default");
    config.intervention.co_observe_permille = 1000;
    let all = pairs(&config, &state);
    assert_eq!(all.len(), 400);
    for pair in &all {
        let mut two = vec![
            pair.actor.clone().unwrap(),
            pair.counterpart.clone().unwrap(),
        ];
        two.sort();
        assert_eq!(two, ["b", "c"]);
        assert_eq!(pair.matter.as_deref(), Some("a 给主人喂松饼"));
        assert!(pair.reason.contains("一伙"));
        assert!(state.directions.is_empty());
    }
    config.intervention.co_observe_permille = 500;
    assert!((140..260).contains(&pairs(&config, &state).len()));
    // A bystander already co-observing with the same partner for two turns is not paired again.
    config.intervention.co_observe_permille = 1000;
    let mut repeated = state.clone();
    for turn in repeated.topology.turns.iter_mut() {
        let mut co = structure(Kind::CoObserve, &["b", "c"], turn.turn);
        co.matter = "旁观".into();
        turn.structures.push(co);
    }
    assert!(pairs(&config, &repeated).is_empty());
}
