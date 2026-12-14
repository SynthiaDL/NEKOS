use super::*;
fn activity(matter: &str, continues: Option<usize>) -> Activity {
    Activity {
        matter: matter.into(),
        participants: vec!["a".into(), "b".into()],
        shortest: Span::FewMinutes,
        longest: Span::QuarterHour,
        duration_basis: DurationBasis::CommonSense,
        continues,
        since: None,
    }
}
fn turn(n: usize, a: Activity) -> Turn {
    Turn {
        turn: n,
        activities: vec![a],
        scenes: vec![],
    }
}
fn load(turns: &[Turn]) -> Result<State> {
    let mut state = State::default();
    state.refresh(
        turns,
        &turns
            .iter()
            .map(|t| (t.turn, "committed"))
            .collect::<Vec<_>>(),
        &["a".into(), "b".into(), "c".into()],
    )?;
    state.stamp(
        &|n| {
            Some(format!(
                "2026-10-22T{:02}:{:02}:00Z",
                10 + n / 12,
                (n * 5) % 60
            ))
        },
        &|n| Some(format!("2026-10-22T12:{n:02}:00Z")),
    );
    Ok(state)
}
#[test]
fn empty_projection_preserves_boundary_and_cannot_continue_missing_records() {
    let state = State {
        turns: vec![],
        recognized_through_turn: 7,
    };
    let characters = ["a".into(), "b".into()];
    let mut rejected = state.clone();
    assert!(
        rejected
            .refresh(
                &[turn(8, activity("interaction", Some(0)))],
                &[(7, "old"), (8, "new")],
                &characters,
            )
            .is_err()
    );
    assert_eq!(rejected, state);
    let mut scene_continuation = turn(8, activity("interaction", None));
    scene_continuation.scenes.push(ActivityScene {
        matter: "breakfast".into(),
        participants: vec!["a".into(), "b".into()],
        shortest: Span::FewMinutes,
        longest: Span::QuarterHour,
        duration_basis: DurationBasis::CommonSense,
        continues: Some(0),
        since: None,
    });
    assert!(
        rejected
            .refresh(&[scene_continuation], &[(8, "new")], &characters)
            .is_err()
    );
    assert_eq!(rejected, state);

    let mut resumed = state;
    resumed
        .refresh(
            &[turn(8, activity("interaction", None))],
            &[(7, "old"), (8, "new")],
            &characters,
        )
        .unwrap();
    assert_eq!(resumed.recognized_through_turn, 8);
    assert_eq!(resumed.turns.len(), 1);
    assert_eq!(resumed.turns[0].turn, 8);
    assert!(resumed.turns[0].activities[0].since.is_none());
}
#[test]
fn first_turn_without_known_start_uses_committed_observation_and_carries_it() {
    let mut state = State::default();
    state
        .refresh(
            &[
                turn(1, activity("actual activity", None)),
                turn(2, activity("same activity", Some(0))),
            ],
            &[(1, "first"), (2, "second")],
            &["a".into(), "b".into()],
        )
        .unwrap();
    state.stamp(&|_| None, &|turn| {
        Some(format!("2026-10-22T10:{turn:02}:00Z"))
    });
    let start = state.turns[1].activities[0].since().unwrap();
    assert_eq!(start.turn, Some(1));
    assert_eq!(start.at, None);
    assert_eq!(start.observed_at.as_deref(), Some("2026-10-22T10:01:00Z"));
}
#[test]
fn same_participants_new_activity_resets_clock_while_explicit_continuation_carries_it() {
    let state = load(&[
        turn(1, activity("discussing breakfast preparation", None)),
        turn(2, activity("discussing breakfast preparation", Some(0))),
        turn(3, activity("inviting a companion to taste tea", None)),
    ])
    .unwrap();
    assert_eq!(state.turns[1].activities[0].since().unwrap().turn, Some(1));
    assert_eq!(state.turns[2].activities[0].since().unwrap().turn, Some(3));
    assert_eq!(
        state.turns[2].activities[0].since().unwrap().at.as_deref(),
        Some("2026-10-22T10:15:00Z")
    );
}
#[test]
fn stated_duration_updates_a_continuing_activity_and_common_sense_does_not() {
    let mut second = activity("continued", Some(0));
    second.shortest = Span::Hour;
    second.longest = Span::Hours;
    let mut third = second.clone();
    third.duration_basis = DurationBasis::Stated;
    let state = load(&[
        turn(1, activity("start", None)),
        turn(2, second),
        turn(3, third),
    ])
    .unwrap();
    assert_eq!(
        state.turns[1].activities[0]
            .since()
            .unwrap()
            .estimate
            .longest,
        Span::QuarterHour
    );
    assert_eq!(
        state.turns[2].activities[0]
            .since()
            .unwrap()
            .estimate
            .longest,
        Span::Hours
    );
    assert_eq!(state.turns[2].activities[0].since().unwrap().turn, Some(1));
}
#[test]
fn invalid_continuations_participants_and_injected_starts_fail_atomically() {
    let initial = load(&[turn(1, activity("start", None))]).unwrap();
    let mut invalids = vec![activity("bad", Some(1))];
    let mut a = activity("bad", Some(0));
    a.participants = vec!["c".into()];
    invalids.push(a);
    let mut a = activity("bad", None);
    a.participants.push("a".into());
    invalids.push(a);
    let mut a = activity("bad", None);
    a.shortest = Span::Hours;
    invalids.push(a);
    let mut a = activity("bad", None);
    a.since = Some(ActivityStart {
        turn: Some(1),
        at: None,
        observed_at: None,
        estimate: Estimate {
            shortest: Span::FewMinutes,
            longest: Span::QuarterHour,
        },
    });
    invalids.push(a);
    for a in invalids {
        let mut state = initial.clone();
        assert!(
            state
                .refresh(
                    &[turn(2, a)],
                    &[(1, "committed"), (2, "committed")],
                    &["a".into(), "b".into(), "c".into()]
                )
                .is_err()
        );
        assert_eq!(state, initial);
    }
    assert!(
        load(&[
            turn(1, activity("start", None)),
            turn(3, activity("gap", Some(0)))
        ])
        .is_err()
    );
    let mut second = turn(2, activity("first continuation", Some(0)));
    second
        .activities
        .push(activity("duplicate continuation", Some(0)));
    assert!(load(&[turn(1, activity("start", None)), second]).is_err());
}
#[test]
fn a_large_initial_batch_carries_start_before_trimming_history() {
    let turns: Vec<_> = (1..=12)
        .map(|n| turn(n, activity("same activity", (n > 1).then_some(0))))
        .collect();
    let state = load(&turns).unwrap();
    assert_eq!(state.turns.len(), 8);
    assert_eq!(
        state.turns.last().unwrap().activities[0]
            .since()
            .unwrap()
            .turn,
        Some(1)
    );
}
#[test]
fn solitary_actions_are_not_accepted_or_used_as_direct_interaction_occupancy() {
    let mut alone = activity("drinking tea alone", None);
    alone.participants.truncate(1);
    assert!(load(&[turn(1, alone.clone())]).is_err());
    // Occupancy has the same participant requirement as ordinary recognition.
    let state = State {
        turns: vec![turn(1, alone)],
        recognized_through_turn: 1,
    };
    assert_eq!(state.current_activities().count(), 0);
}
#[test]
fn scene_continuity_is_separate_and_cannot_duplicate_a_person() {
    let scene = |matter: &str, continues| ActivityScene {
        matter: matter.into(),
        participants: vec!["a".into(), "b".into()],
        shortest: Span::QuarterHour,
        longest: Span::Hour,
        duration_basis: DurationBasis::CommonSense,
        continues,
        since: None,
    };
    let mut first = turn(1, activity("talk", None));
    first.scenes = vec![scene("breakfast", None)];
    let mut second = turn(2, activity("new conversation", None));
    second.scenes = vec![scene("breakfast", Some(0))];
    let state = load(&[first.clone(), second.clone()]).unwrap();
    assert_eq!(state.scene_of("a").unwrap().since().unwrap().turn, Some(1));
    assert_eq!(state.turns[1].activities[0].since().unwrap().turn, Some(2));
    second.scenes.push(scene("another occasion", None));
    assert!(load(&[first, second]).is_err());
}
#[test]
fn activity_start_is_strict_and_activity_since_omits_from_schema() {
    let start = serde_json::json!({
        "turn": 1,
        "at": "2026-10-22T10:00:00Z",
        "observed_at": null,
        "estimate": { "shortest": "few_minutes", "longest": "quarter_hour" }
    });
    assert!(serde_json::from_value::<ActivityStart>(start.clone()).is_ok());
    let mut extra = start.clone();
    extra["legacy"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ActivityStart>(extra).is_err());
    let mut null_estimate = start;
    null_estimate["estimate"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<ActivityStart>(null_estimate).is_err());

    let activity_json = serde_json::json!({
        "matter": "tea",
        "participants": ["a", "b"],
        "shortest": "few_minutes",
        "longest": "quarter_hour",
        "duration_basis": "common_sense",
        "continues": null
    });
    let decoded: Activity = serde_json::from_value(activity_json).unwrap();
    assert!(decoded.since.is_none());
    let schema = serde_json::to_value(schemars::schema_for!(Activity)).unwrap();
    assert!(schema["properties"].get("since").is_none());
    let scene_schema = serde_json::to_value(schemars::schema_for!(ActivityScene)).unwrap();
    assert!(scene_schema["properties"].get("since").is_none());
}
