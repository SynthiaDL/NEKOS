use super::support::{chain, history, structure};
use nekos::components::planning::drama::topology::Kind;
use nekos::components::planning::drama::topology::State;
use nekos::components::planning::drama::topology::Structure;
use nekos::components::planning::drama::topology::Turn;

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
    assert_eq!(state.recognized_through_turn, 10);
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
