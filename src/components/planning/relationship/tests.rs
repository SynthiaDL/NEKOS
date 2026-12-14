use super::*;

fn fixture() -> Config {
    let candidates = vec![
        Candidate {
            id: "a-fond".into(),
            actor: "a".into(),
            facet_id: "fond".into(),
            counterpart: "b".into(),
            characterization: "admire b".into(),
            activation: crate::components::planning::characterization::Activation::Evidence,
            prerequisite: "b is perceptible".into(),
            weight: 1,
        },
        Candidate {
            id: "a-close".into(),
            actor: "a".into(),
            facet_id: "close".into(),
            counterpart: "b".into(),
            characterization: "seek b's company".into(),
            activation: crate::components::planning::characterization::Activation::Evidence,
            prerequisite: "can remain together".into(),
            weight: 3,
        },
        Candidate {
            id: "b-fond".into(),
            actor: "b".into(),
            facet_id: "fond".into(),
            counterpart: "a".into(),
            characterization: "admire a".into(),
            activation: crate::components::planning::characterization::Activation::Evidence,
            prerequisite: "a is perceptible".into(),
            weight: 1,
        },
    ];
    Config {
        enabled: true,
        base_probability: 0.2,
        missed_probability_step: 0.05,
        groups: vec![
            Group {
                id: "a-b".into(),
                actor: "a".into(),
                counterpart: "b".into(),
                definition: "a expresses affection towards b".into(),
                candidate_ids: vec!["a-fond".into(), "a-close".into()],
            },
            Group {
                id: "b-a".into(),
                actor: "b".into(),
                counterpart: "a".into(),
                definition: "b expresses affection towards a".into(),
                candidate_ids: vec!["b-fond".into()],
            },
        ],
        candidates,
        writer_contract: "fixture relationship writer contract".into(),
    }
}

fn opportunity(group: &str, ids: &[&str]) -> Opportunity {
    Opportunity {
        group_id: group.into(),
        candidate_ids: ids.iter().map(|id| (*id).to_owned()).collect(),
    }
}

fn observation(group: &str, turns: &[usize]) -> Observation {
    Observation {
        group_id: group.into(),
        turns: turns.to_vec(),
    }
}

#[test]
fn starts_at_twenty_percent_and_reaches_certainty_without_capping_the_counter() {
    let config = fixture();
    let mut state = State::default();
    let opportunity = opportunity("a-b", &["a-fond"]);
    for turn in 1..=20 {
        state
            .advance(
                &config,
                &config.candidates,
                std::slice::from_ref(&opportunity),
                turn,
                "seed",
            )
            .unwrap();
        let trace = &state.trace.as_ref().unwrap().groups[0];
        assert_eq!(trace.missed_before, turn - 1);
        assert_eq!(
            trace.probability,
            (0.2 + 0.05 * f64::from(u32::try_from(turn - 1).unwrap())).min(1.0)
        );
        if turn >= 17 {
            assert!(state.selection_for_turn(turn).is_some());
        }
    }
    assert_eq!(state.groups["a-b"].missed_opportunities, 20);
}

#[test]
fn draw_does_not_reset_and_realized_prose_resets_without_cooldown() {
    let mut config = fixture();
    config.base_probability = 1.0;
    let mut state = State::default();
    let opportunities = [opportunity("a-b", &["a-fond"])];
    state
        .advance(&config, &config.candidates, &opportunities, 1, "seed")
        .unwrap();
    assert!(state.selection_for_turn(1).is_some());
    assert_eq!(state.groups["a-b"].missed_opportunities, 1);
    state
        .observe(&config, &[observation("a-b", &[1])], 1)
        .unwrap();
    assert_eq!(state.groups["a-b"].missed_opportunities, 0);
    config.base_probability = 0.2;
    state
        .advance(&config, &config.candidates, &opportunities, 2, "seed")
        .unwrap();
    assert_eq!(state.trace.as_ref().unwrap().groups[0].probability, 0.2);
    assert_eq!(state.groups["a-b"].missed_opportunities, 1);
    assert!(state.selection_for_turn(1).is_none());
}

#[test]
fn natural_prose_resets_even_when_no_direction_was_selected() {
    let mut config = fixture();
    config.base_probability = 0.0;
    config.missed_probability_step = 0.0;
    let mut state = State::default();
    let opportunities = [opportunity("a-b", &["a-fond"])];
    state
        .advance(&config, &config.candidates, &opportunities, 1, "seed")
        .unwrap();
    assert!(state.choice.is_none());
    state
        .observe(&config, &[observation("a-b", &[1])], 1)
        .unwrap();
    assert_eq!(state.groups["a-b"].missed_opportunities, 0);
    assert_eq!(state.groups["a-b"].evidence_through, 1);
}

#[test]
fn only_supplied_opportunities_accumulate_and_all_groups_do_so_independently() {
    let config = fixture();
    let mut state = State::default();
    state
        .advance(&config, &config.candidates, &[], 1, "seed")
        .unwrap();
    assert!(state.groups.is_empty());
    let opportunities = [
        opportunity("a-b", &["a-fond"]),
        opportunity("b-a", &["b-fond"]),
    ];
    state
        .advance(&config, &config.candidates, &opportunities, 2, "seed")
        .unwrap();
    assert_eq!(state.groups["a-b"].missed_opportunities, 1);
    assert_eq!(state.groups["b-a"].missed_opportunities, 1);
    state
        .advance(&config, &config.candidates, &opportunities[..1], 3, "seed")
        .unwrap();
    assert_eq!(state.groups["a-b"].missed_opportunities, 2);
    assert_eq!(state.groups["b-a"].missed_opportunities, 1);
}

#[test]
fn pool_order_and_catalog_order_do_not_change_draws_or_existing_weight_ratios() {
    let mut config = fixture();
    config.base_probability = 1.0;
    let first = [
        opportunity("a-b", &["a-close", "a-fond"]),
        opportunity("b-a", &["b-fond"]),
    ];
    let second = [
        opportunity("b-a", &["b-fond"]),
        opportunity("a-b", &["a-fond", "a-close"]),
    ];
    for n in 0..128 {
        let seed = format!("seed-{n}");
        let mut a = State::default();
        let mut b = State::default();
        a.advance(&config, &config.candidates, &first, 1, &seed)
            .unwrap();
        let mut reversed = config.candidates.clone();
        reversed.reverse();
        b.advance(&config, &reversed, &second, 1, &seed).unwrap();
        assert_eq!(a, b);
        assert!(a.choice.is_some());
        let trace = a.trace.as_ref().unwrap();
        if trace.selected_group.as_deref() == Some("a-b") {
            let (index, _) =
                super::super::drama::pick(&seed, "relationship-candidate-a-b", &[3, 1]);
            assert_eq!(
                a.choice.as_ref().unwrap().candidate_id,
                ["a-close", "a-fond"][index]
            );
        }
    }
}

#[test]
fn invalid_evidence_and_replayed_evidence_are_atomic() {
    let config = fixture();
    let mut state = State::default();
    state.groups.insert(
        "a-b".into(),
        GroupState {
            missed_opportunities: 5,
            evidence_through: 0,
        },
    );
    for observations in [
        vec![observation("a-b", &[1]), observation("unknown", &[1])],
        vec![observation("a-b", &[1, 1])],
        vec![observation("a-b", &[2])],
        vec![observation("a-b", &[])],
        vec![observation("a-b", &[1]), observation("a-b", &[1])],
    ] {
        let before = state.clone();
        assert!(state.observe(&config, &observations, 1).is_err());
        assert_eq!(state, before);
    }
    state
        .observe(&config, &[observation("a-b", &[1])], 1)
        .unwrap();
    let before = state.clone();
    assert!(
        state
            .observe(&config, &[observation("a-b", &[1])], 1)
            .is_err()
    );
    assert_eq!(state, before);
}

#[test]
fn unknown_duplicate_empty_and_zero_weight_opportunities_leave_state_unchanged() {
    let mut config = fixture();
    config.candidates[1].weight = 0;
    for opportunities in [
        vec![opportunity("unknown", &["a-fond"])],
        vec![opportunity("a-b", &[])],
        vec![opportunity("a-b", &["a-fond", "a-fond"])],
        vec![opportunity("a-b", &["b-fond"])],
        vec![opportunity("a-b", &["a-close"])],
        vec![
            opportunity("a-b", &["a-fond"]),
            opportunity("a-b", &["a-fond"]),
        ],
    ] {
        let mut state = State::default();
        let before = state.clone();
        assert!(
            state
                .advance(&config, &config.candidates, &opportunities, 1, "seed")
                .is_err()
        );
        assert_eq!(state, before);
    }
}

#[test]
fn replay_stale_turn_and_counter_overflow_are_atomic() {
    let config = fixture();
    let opportunities = [opportunity("a-b", &["a-fond"])];
    let mut state = State::default();
    state
        .advance(&config, &config.candidates, &opportunities, 2, "seed")
        .unwrap();
    let before = state.clone();
    for turn in [1, 2] {
        assert!(
            state
                .advance(&config, &config.candidates, &opportunities, turn, "seed")
                .is_err()
        );
        assert_eq!(state, before);
    }
    state.groups.get_mut("a-b").unwrap().missed_opportunities = usize::MAX;
    let before = state.clone();
    assert!(
        state
            .advance(&config, &config.candidates, &opportunities, 3, "seed")
            .is_err()
    );
    assert_eq!(state, before);
}

#[test]
fn persisted_fork_keeps_counters_and_turn_bound_projection() {
    let mut config = fixture();
    config.base_probability = 1.0;
    let mut state = State::default();
    let opportunities = [opportunity("a-b", &["a-fond"])];
    state
        .advance(&config, &config.candidates, &opportunities, 1, "seed")
        .unwrap();
    let mut branch: State = serde_json::from_value(serde_json::to_value(&state).unwrap()).unwrap();
    assert_eq!(branch, state);
    branch
        .advance(&config, &config.candidates, &[], 2, "branch-seed")
        .unwrap();
    assert!(branch.selection_for_turn(2).is_none());
    assert!(state.selection_for_turn(1).is_some());
    assert_eq!(branch.groups["a-b"].missed_opportunities, 1);
}

#[test]
fn disabled_config_neither_draws_nor_accumulates_and_enabled_validates_group_membership() {
    let mut config = fixture();
    config.enabled = false;
    let mut state = State::default();
    state
        .advance(
            &config,
            &config.candidates,
            &[opportunity("a-b", &["a-fond"])],
            1,
            "seed",
        )
        .unwrap();
    assert!(state.choice.is_none());
    assert!(state.groups.is_empty());
    config.groups[1].candidate_ids.push("a-fond".into());
    assert!(config.validate(&config.candidates).is_ok());
    config.enabled = true;
    assert!(config.validate(&config.candidates).is_err());
    for base in [f64::NAN, -0.1, 1.1] {
        let mut config = fixture();
        config.enabled = false;
        config.base_probability = base;
        assert!(config.validate(&config.candidates).is_err());
    }
    let mut blank_contract = fixture();
    blank_contract.writer_contract = "   ".into();
    assert!(blank_contract.validate(&blank_contract.candidates).is_err());
    blank_contract.enabled = false;
    assert!(blank_contract.validate(&blank_contract.candidates).is_ok());
}

#[test]
fn independent_catalog_checks_candidate_fields_and_reports_the_candidate_id() {
    for field in ["actor", "counterpart", "characterization", "prerequisite"] {
        let mut config = fixture();
        let candidate = &mut config.candidates[0];
        match field {
            "actor" => candidate.actor.clear(),
            "counterpart" => candidate.counterpart.clear(),
            "characterization" => candidate.characterization.clear(),
            "prerequisite" => candidate.prerequisite.clear(),
            _ => unreachable!(),
        }
        let error = config.validate(&config.candidates).unwrap_err().to_string();
        assert!(error.contains("a-fond"));
        assert!(error.contains(field));
    }
    let mut config = fixture();
    config.candidates[0].counterpart = config.candidates[0].actor.clone();
    assert!(config.validate(&config.candidates).is_err());
    let mut config = fixture();
    config.candidates.push(config.candidates[0].clone());
    assert!(
        config
            .validate(&config.candidates)
            .unwrap_err()
            .to_string()
            .contains("duplicate candidate.id a-fond")
    );
}
