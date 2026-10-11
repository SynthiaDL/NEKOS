#![allow(clippy::float_cmp)]
use nekos::{drama::*, drama_events::Citation, drama_realization::*, drama_topology::*};
fn structure(kind: Kind, names: &[&str], _turn: usize) -> Structure {
    Structure {
        kind,
        participants: names.iter().map(|s| (*s).into()).collect(),
        initiators: vec![names.iter().min().unwrap().to_string()],
        matter: "committed".into(),
    }
}
fn history(first: Vec<Structure>, second: Vec<Structure>) -> State {
    let mut state = State::default();
    state
        .refresh(
            &[
                Turn {
                    turn: 1,
                    structures: first,
                },
                Turn {
                    turn: 2,
                    structures: second,
                },
            ],
            &[(1, "committed".into()), (2, "committed".into())],
            &["a".into(), "b".into(), "c".into(), "player".into()],
        )
        .unwrap();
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
    let record: Structure = serde_json::from_value(old).unwrap();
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
        enabled: true,
        event_designer: nekos::drama_events::DesignerConfig::default(),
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
        metrics: None,
        reviews: vec![],
        block_new_reason: None,
        facts: nekos::drama_events::FactReview::default(),
        topology_turns: vec![],
        required_actors: vec![],
        eligibility: actors
            .iter()
            .map(|a| Eligibility {
                actor: a.clone(),
                available: true,
                exclusions: vec![],
                active_facets: vec![],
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
        .advance(
            config,
            assessment,
            actors,
            "player",
            &seed.to_string(),
            3,
            "2026-10-04T10:00:00Z",
            0.0,
            &[1, 2],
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
                assert!(next.main.is_none());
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
                assert!(next.main.as_ref().unwrap().topology_allocation);
                assert_eq!(next.history.len(), 1);
                assert_eq!(next.cooldown_remaining, 2);
            }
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
        evidence: vec![Citation {
            turn: 2,
            quote: "committed".into(),
        }],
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
        state.writer_brief(3)["omitted_actors"],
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
        Some(nekos::drama_events::Opening {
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
    assert!(accepted.main.as_ref().unwrap().opening.is_some());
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
    assessment
        .eligibility
        .iter_mut()
        .find(|e| e.actor == "c")
        .unwrap()
        .available = false;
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
                next.main
                    .as_ref()
                    .unwrap()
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
        assert!(next.main.is_none());
        assert!(next.pending_allocation.is_none());
        assert!(
            next.topology
                .adjustments
                .iter()
                .all(|a| a.action != Some(Action::Rewire))
        );
    }
}
