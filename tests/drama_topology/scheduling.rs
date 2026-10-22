use super::support::{advance, fixture, history, structure};
use nekos::components::planning::drama::ActiveFacet;
use nekos::components::planning::drama::ActivityCoupling;
use nekos::components::planning::drama::DramaConfig;
use nekos::components::planning::drama::DramaState;
use nekos::components::planning::drama::Impact;
use nekos::components::planning::drama::events::Citation;
use nekos::components::planning::drama::realization::Scale;
use nekos::components::planning::drama::realization::default_profiles;
use nekos::components::planning::drama::topology::ActivityScene;
use nekos::components::planning::drama::topology::AdjustmentAction;
use nekos::components::planning::drama::topology::DurationBasis;
use nekos::components::planning::drama::topology::Key;
use nekos::components::planning::drama::topology::Kind;
use nekos::components::planning::drama::topology::RequiredActor;
use nekos::components::planning::drama::topology::Span;

#[test]
fn topology_batch_respects_remaining_direction_capacity() {
    let (mut config, mut assessment, _, _) = fixture(Kind::IndependentEnvironment, &["a"]);
    let actors: Vec<String> = ["a", "b", "c", "d", "e", "f"]
        .into_iter()
        .map(String::from)
        .collect();
    config.facets_mut()[0].characters = actors.clone();
    config.intervention_mut().max_direction_actors = 1;
    assessment.eligibility = actors
        .iter()
        .map(|actor| {
            let mut value = assessment.eligibility[0].clone();
            value.actor.clone_from(actor);
            value
        })
        .collect();
    let structures: Vec<_> = actors
        .iter()
        .map(|actor| structure(Kind::IndependentEnvironment, &[actor], 1))
        .collect();
    let names: Vec<_> = actors
        .iter()
        .map(String::as_str)
        .chain(std::iter::once("player"))
        .collect();
    let state = DramaState {
        topology: super::support::chain(vec![structures.clone(), structures], &names),
        cooldown_remaining: 2,
        ..Default::default()
    };
    let mut saw_allocation = false;
    for seed in 0..100 {
        let mut next = state.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        let count: usize = next
            .directions
            .iter()
            .chain(next.pending_allocation.iter().map(|p| &p.direction))
            .map(|d| d.core.selections.len())
            .sum();
        assert!(count <= 1, "seed {seed}: allocated {count} actors");
        saw_allocation |= count == 1;
    }
    assert!(saw_allocation);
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
        actors_drawn[usize::from(a.actor().map(String::as_str) == Some("b"))] += 1;
        match &a.action {
            AdjustmentAction::Omit { .. } => {
                counts[0] += 1;
                assert!(next.directions.is_empty());
            }
            AdjustmentAction::Rewire {
                target_initiators, ..
            } => {
                counts[1] += 1;
                let mut participants = vec![
                    a.actor().cloned().unwrap(),
                    a.counterpart().cloned().unwrap(),
                ];
                participants.sort();
                assert!(!state.topology.repeated().contains_key(&Key {
                    kind: Kind::Dyadic,
                    participants,
                    initiators: target_initiators.clone(),
                }));
                assert_eq!(*target_initiators, vec![a.actor().cloned().unwrap()]);
                assert!(next.directions[0].topology_allocation);
                assert_eq!(next.cast_history.len(), 1);
                assert_eq!(next.cooldown_remaining, 2);
            }
            AdjustmentAction::Unchanged | AdjustmentAction::Pair { .. } => {
                unreachable!("no bystanders share a scene")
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
    config.facets_mut()[0].planner_interruptible = false;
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
    assert_eq!(
        next.topology.adjustments[0].action,
        AdjustmentAction::Unchanged
    );
    assert_eq!(next.topology.omitted().len(), 0);
    assessment.required_actors.clear();
    assessment.eligibility[2].available = false;
    assessment.eligibility[2].present = false;
    // No allowed new counterpart: a is protected, c unavailable, player isn't a profile target.
    for seed in 0..100 {
        let mut next = state.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        assert_eq!(
            next.topology.adjustments[0].actor().map(String::as_str),
            Some("b")
        );
        assert!(matches!(
            next.topology.adjustments[0].action,
            AdjustmentAction::Omit { .. }
        ));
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
    state = (0..100)
        .find_map(|seed| {
            let mut next = state.clone();
            advance(&config, &assessment, &mut next, &actors, seed);
            matches!(
                next.topology.adjustments[0].action,
                AdjustmentAction::Omit { .. }
            )
            .then_some(next)
        })
        .expect("at least one production draw exercises omission");
    assert_eq!(state.topology.adjustments.len(), 2);
    assert!(
        state
            .topology
            .adjustments
            .iter()
            .all(|a| matches!(a.action, AdjustmentAction::Omit { .. }))
    );
    assert_eq!(state.topology.omitted().len(), 1);
    assert_eq!(state.creative, creative);
    assert!(state.cast_history.is_empty());
    assert_eq!(
        serde_json::to_value(state.writer_projection(3)).unwrap()["omitted_actors"],
        serde_json::json!(["a"])
    );
}

#[test]
fn multi_beat_rewire_waits_for_opening_and_failed_opening_falls_back_without_consuming() {
    let (mut config, assessment, state, actors) = fixture(Kind::IndependentEnvironment, &["a"]);
    config.facets_mut()[0].impact = Impact::MultiBeatOnly;
    config.facets_mut()[0].profiles = default_profiles()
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
    assert!(next.cast_history.is_empty());
    let checked = config.clone().check(&actors).unwrap();
    let pending_id = next
        .pending_allocation
        .as_ref()
        .unwrap()
        .direction
        .core
        .id
        .clone();
    let before = next.clone();
    assert!(
        next.accept_opening("another-direction", None, &checked, 3)
            .is_err()
    );
    assert_eq!(next, before);
    next.accept_opening(&pending_id, None, &checked, 3).unwrap();
    assert!(matches!(
        next.topology.adjustments[0].action,
        AdjustmentAction::Omit { .. }
    ));
    assert!(next.cast_history.is_empty());
    assert_eq!(next.pressure, 7.0);
    assert_eq!(next.cooldown_remaining, 2);
    let mut accepted = retry;
    accepted
        .accept_opening(
            &pending_id,
            Some(nekos::components::planning::drama::events::Opening {
                beginning: "start".into(),
                new_details: vec![],
                actors: vec!["a".into(), "b".into()],
                selection_actors: vec!["a".into()],
                unresolved: "next step".into(),
            }),
            &checked,
            3,
        )
        .unwrap();
    assert_eq!(accepted.cast_history.len(), 1);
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
            assert!(!matches!(adjustment.action, AdjustmentAction::Unchanged));
            if let Some(counterpart) = adjustment.counterpart() {
                assert!(!omitted.contains(counterpart));
            }
        }
    }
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
        if matches!(adjustment.action, AdjustmentAction::Rewire { .. }) {
            assert_eq!(adjustment.actor().map(String::as_str), Some("b"));
            assert_eq!(adjustment.counterpart().map(String::as_str), Some("a"));
            assert!(
                matches!(&adjustment.action, AdjustmentAction::Rewire { target_initiators, .. } if target_initiators == &vec!["b".to_string()])
            );
            found = true;
        }
    }
    assert!(found);
}

#[test]
fn coupled_topology_rewire_cannot_escape_single_beat_subset() {
    let (mut config, assessment, mut state, actors) = fixture(Kind::Dyadic, &["a", "b"]);
    config.intervention_mut().activity_coupling.enabled = true;
    config.intervention_mut().activity_coupling.verbal_facets = vec!["play".into()];
    config.facets_mut()[0].profiles = default_profiles();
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
            .any(|a| matches!(a.action, AdjustmentAction::Rewire { .. }))
        {
            saw_rewire = true;
            assert!(
                next.directions[0]
                    .core
                    .selections
                    .iter()
                    .all(|s| s.realization.scale == Scale::SingleBeat)
            );
        }
    }
    assert!(saw_rewire);
    config
        .intervention_mut()
        .activity_coupling
        .verbal_facets
        .clear();
    for seed in 0..30 {
        let mut next = state.clone();
        advance(&config, &assessment, &mut next, &actors, seed);
        assert!(next.directions.is_empty());
        assert!(next.pending_allocation.is_none());
        assert!(
            next.topology
                .adjustments
                .iter()
                .all(|a| !matches!(a.action, AdjustmentAction::Rewire { .. }))
        );
    }
}

#[test]
fn lone_bystander_comments_are_paired_into_co_observation_by_probability() {
    let (mut config, assessment, mut state, actors) = fixture(Kind::Dyadic, &["a", "player"]);
    let scene = ActivityScene {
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
    let pairs = |config: &DramaConfig, state: &DramaState| {
        (0..400)
            .filter_map(|seed| {
                let mut next = state.clone();
                advance(config, &assessment, &mut next, &actors, seed);
                next.topology
                    .adjustments
                    .into_iter()
                    .find(|a| matches!(a.action, AdjustmentAction::Pair { .. }))
            })
            .collect::<Vec<_>>()
    };
    assert!(pairs(&config, &state).is_empty(), "disabled by default");
    config.intervention_mut().co_observe_permille = 1000;
    let all = pairs(&config, &state);
    assert_eq!(all.len(), 400);
    for pair in &all {
        let mut two = vec![
            pair.actor().cloned().unwrap(),
            pair.counterpart().cloned().unwrap(),
        ];
        two.sort();
        assert_eq!(two, ["b", "c"]);
        assert!(
            matches!(&pair.action, AdjustmentAction::Pair { matter, .. } if matter == "a 给主人喂松饼")
        );
        assert!(pair.reason.contains("一伙"));
        assert!(state.directions.is_empty());
    }
    config.intervention_mut().co_observe_permille = 500;
    assert!((140..260).contains(&pairs(&config, &state).len()));
    // A bystander already co-observing with the same partner for two turns is not paired again.
    config.intervention_mut().co_observe_permille = 1000;
    let mut repeated = state.clone();
    for turn in &mut repeated.topology.turns {
        let mut co = structure(Kind::CoObserve, &["b", "c"], turn.turn);
        co.matter = "旁观".into();
        turn.structures.push(co);
    }
    assert!(pairs(&config, &repeated).is_empty());
}
