use super::support::{chain_from, chain_scenes, scene, structure};
use nekos::components::planning::drama::topology::ActivityScene;
use nekos::components::planning::drama::topology::DurationBasis;
use nekos::components::planning::drama::topology::Estimate;
use nekos::components::planning::drama::topology::Kind;
use nekos::components::planning::drama::topology::Span;
use nekos::components::planning::drama::topology::State;
use nekos::components::planning::drama::topology::Turn;

#[test]
fn activity_estimates_are_kept_from_the_start_unless_a_duration_is_stated() {
    let names = ["a", "b", "c", "player"];
    let range = |shortest, longest| Estimate { shortest, longest };
    let with = |shortest, longest, basis| {
        let mut s = structure(Kind::Dyadic, &["a", "b"], 1);
        s.interaction = nekos::components::planning::drama::topology::StructureKind::Dyadic {
            duration: nekos::components::planning::drama::topology::ActivityDuration::Estimated(
                nekos::components::planning::drama::topology::Duration {
                    estimate: Estimate { shortest, longest },
                    basis,
                },
            ),
            since: None,
        };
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
    let since = |turn: usize| {
        state.turns[turn - 1].structures[0]
            .since()
            .cloned()
            .unwrap()
    };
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
    let mut missing = serde_json::to_value(structure(Kind::Dyadic, &["a", "b"], 1)).unwrap();
    missing["longest"] = serde_json::Value::Null;
    assert!(
        serde_json::from_value::<nekos::components::planning::drama::topology::Structure>(missing)
            .is_err()
    );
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

    let refresh = |scenes: Vec<ActivityScene>| {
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
    if let nekos::components::planning::drama::topology::StructureKind::Dyadic {
        duration:
            nekos::components::planning::drama::topology::ActivityDuration::Estimated(duration),
        ..
    } = &mut reversed.interaction
    {
        duration.estimate.shortest = Span::Hours;
    }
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
