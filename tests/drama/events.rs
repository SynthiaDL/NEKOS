use super::support::{citation, event};
use nekos::components::planning::drama::events::ActualEvent;
use nekos::components::planning::drama::events::CreativeState;
use nekos::components::planning::drama::events::EventStatus;
use nekos::components::planning::drama::events::EventUpdate;
use nekos::components::planning::drama::events::FactReview;
use strum::VariantArray;

#[test]
fn paused_activity_preserves_requests_resumes_with_evidence_and_closes_normally() {
    let committed = vec![
        (1, "playing"),
        (2, "handed back rope"),
        (3, "playing again"),
        (4, "stopped"),
    ];
    let mut original = event(EventStatus::Active);
    original.unresolved = vec![
        "requested role swap".into(),
        "said she would return after eating".into(),
    ];
    let mut state = CreativeState::default();
    state
        .reconcile(
            &FactReview {
                events: vec![original.clone()],
                ..Default::default()
            },
            &committed,
            &["a".into()],
            "2026-10-14T10:00:00Z",
            2,
        )
        .unwrap();
    let mut update = EventUpdate::from(original);
    update.status = EventStatus::Paused;
    update.changes = vec!["handed back rope".into()];
    update.evidence = vec![citation(2)];
    let mut review = FactReview {
        event_updates: vec![update],
        ..Default::default()
    };
    state
        .reconcile(
            &review,
            &committed,
            &["a".into()],
            "2026-10-14T10:00:00Z",
            3,
        )
        .unwrap();
    assert_eq!(state.events[0].status, EventStatus::Paused);
    assert_eq!(state.events[0].unresolved.len(), 2);
    assert!(state.closed_unattempted().is_empty());
    let paused = state.clone();
    review.event_updates[0].status = EventStatus::Active;
    review.event_updates[0].unresolved.clear();
    review.event_updates[0].evidence.clear();
    assert!(
        state
            .reconcile(
                &review,
                &committed,
                &["a".into()],
                "2026-10-14T10:00:00Z",
                4
            )
            .is_err()
    );
    assert_eq!(state, paused);
    review.event_updates[0].evidence = vec![citation(99)];
    assert!(
        state
            .reconcile(
                &review,
                &committed,
                &["a".into()],
                "2026-10-14T10:00:00Z",
                4
            )
            .is_err()
    );
    assert_eq!(state, paused);
    review.event_updates[0].evidence = vec![citation(3)];
    review.event_updates[0].changes = vec!["playing again; swapped roles".into()];
    state
        .reconcile(
            &review,
            &committed,
            &["a".into()],
            "2026-10-14T10:00:00Z",
            4,
        )
        .unwrap();
    assert_eq!(state.events[0].status, EventStatus::Active);
    assert!(state.events[0].unresolved.is_empty());
    review.event_updates[0].status = EventStatus::Completed;
    review.event_updates[0].evidence = vec![citation(4)];
    state
        .reconcile(
            &review,
            &committed,
            &["a".into()],
            "2026-10-14T10:00:00Z",
            5,
        )
        .unwrap();
    assert_eq!(state.closed_unattempted().len(), 1);
    let closed = state.clone();
    review.event_updates[0].status = EventStatus::Paused;
    assert!(
        state
            .reconcile(
                &review,
                &committed,
                &["a".into()],
                "2026-10-14T10:00:00Z",
                5
            )
            .is_err()
    );
    assert_eq!(state, closed);
}

#[test]
fn activities_need_no_invented_pending_request_and_old_worlds_still_decode() {
    for status in EventStatus::VARIANTS
        .iter()
        .copied()
        .filter(|status| matches!(status, EventStatus::Active | EventStatus::Paused))
    {
        let mut activity = event(status);
        activity.unresolved.clear();
        let mut state = CreativeState::default();
        state
            .reconcile(
                &FactReview {
                    events: vec![activity],
                    ..Default::default()
                },
                &[(1, "ball")],
                &["a".into()],
                "2026-10-14T10:00:00Z",
                2,
            )
            .unwrap();
        let mut world = nekos::components::planning::state::PlanningState::default();
        world.drama.as_mut().unwrap().creative = state;
        let stored = serde_json::to_string(&world).unwrap();
        assert_eq!(
            nekos::components::planning::state::PlanningState::decode(&stored).unwrap(),
            world
        );
    }
    // Existing v16 fields and status spellings require no data migration.
    let legacy = event(EventStatus::Active);
    let encoded = serde_json::to_value(&legacy).unwrap();
    assert_eq!(encoded["status"], "active");
    assert_eq!(
        serde_json::from_value::<ActualEvent>(encoded).unwrap(),
        legacy
    );
    let mut waiting = event(EventStatus::Waiting);
    waiting.player_dependency = Some("player decides".into());
    assert!(
        CreativeState::default()
            .reconcile(
                &FactReview {
                    events: vec![waiting],
                    ..Default::default()
                },
                &[(1, "ball")],
                &["a".into()],
                "2026-10-14T10:00:00Z",
                2
            )
            .is_err()
    );
}

#[test]
fn actual_events_survive_slot_exit_and_only_committed_text_can_register_them() {
    let mut s = CreativeState::default();
    let committed = vec![(1, "ball")];
    let r = FactReview {
        event_updates: vec![],
        events: vec![event(EventStatus::Active)],
        hooks: vec![],
        running_gag: None,
        reactive_performed: None,
        environment_performed: None,
        wish_performed: None,
    };
    s.reconcile(&r, &committed, &["a".into()], "2026-10-04T10:00:00Z", 2)
        .unwrap();
    assert_eq!(s.events.len(), 1);
    assert!(s.closed_unattempted().is_empty());
    let before = s.clone();
    assert!(
        s.reconcile(
            &FactReview::default(),
            &committed,
            &["a".into()],
            "2026-10-04T10:00:00Z",
            3
        )
        .is_ok()
    );
    assert_eq!(s, before);
    let mut bad = r;
    bad.events[0].evidence = vec![citation(2)];
    assert!(
        s.reconcile(&bad, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
            .is_err()
    );
    assert_eq!(s, before);
}

#[test]
fn event_deltas_preserve_stable_fields_and_append_only_new_history() {
    let mut state = CreativeState::default();
    let committed = vec![(1, "ball"), (2, "retrieved ball")];
    state
        .reconcile(
            &FactReview {
                events: vec![event(EventStatus::Active)],
                ..FactReview::default()
            },
            &committed,
            &["a".into()],
            "2026-10-04T10:00:00Z",
            2,
        )
        .unwrap();
    let mut delta = FactReview {
        event_updates: vec![EventUpdate {
            id: "actual-1".into(),
            status: EventStatus::Completed,
            changes: vec!["retrieved".into()],
            unresolved: vec![],
            player_dependency: None,
            evidence: vec![citation(2)],
        }],
        ..FactReview::default()
    };
    state
        .reconcile(&delta, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
        .unwrap();
    assert_eq!(state.events[0].cause, "found a ball");
    assert_eq!(state.events[0].actors, vec!["a"]);
    assert_eq!(state.events[0].evidence, vec![citation(1), citation(2)]);
    // Duplicate delivery deduplicates changes and citations, without rewriting provenance.
    state
        .reconcile(&delta, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
        .unwrap();
    assert_eq!(state.events[0].changes, vec!["retrieved"]);
    let before = state.clone();
    delta.event_updates[0].status = EventStatus::Active;
    delta.event_updates[0].unresolved = vec!["again".into()];
    assert!(
        state
            .reconcile(&delta, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
            .is_err()
    );
    assert_eq!(state, before);
    delta.event_updates[0].id = "unknown".into();
    assert!(
        state
            .reconcile(&delta, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
            .is_err()
    );
    assert_eq!(state, before);
}

#[test]
fn evidence_accepts_escaped_or_paraphrased_text_but_requires_committed_turn() {
    let committed = vec![(1, "line one\nline two")];
    citation(1).validate(&committed).unwrap();
    citation(1).validate(&committed).unwrap();
    assert!(citation(2).validate(&committed).is_err());
    citation(1).validate(&committed).unwrap();
    let mut activities = nekos::components::planning::drama::activity::State::default();
    activities
        .refresh(
            &[nekos::components::planning::drama::activity::Turn {
                turn: 1,
                scenes: vec![],
                activities: vec![nekos::components::planning::drama::activity::Activity {
                    matter: "line one\\nline two".into(),
                    participants: vec!["a".into(), "b".into()],
                    shortest: nekos::components::planning::drama::activity::Span::FewMinutes,
                    longest: nekos::components::planning::drama::activity::Span::QuarterHour,
                    duration_basis:
                        nekos::components::planning::drama::activity::DurationBasis::CommonSense,
                    continues: None,
                    since: None,
                }],
            }],
            &committed,
            &["a".into(), "b".into()],
        )
        .unwrap();
}

#[test]
fn invalidated_events_roundtrip_require_evidence_stay_closed_and_skip_setups() {
    let invalidated = event(EventStatus::Invalidated);
    let encoded = serde_json::to_value(&invalidated).unwrap();
    assert_eq!(encoded["status"], "invalidated");
    assert_eq!(
        serde_json::from_value::<ActualEvent>(encoded).unwrap(),
        invalidated
    );
    assert!(!EventStatus::Invalidated.is_open());
    assert!(!EventStatus::Invalidated.allows_setup_generation());
    assert!(EventStatus::Completed.allows_setup_generation());
    assert!(EventStatus::Interrupted.allows_setup_generation());

    let committed = vec![(1, "wake me at noon"), (2, "already 13:00 and she woke up")];
    let mut state = CreativeState::default();
    let mut waiting = event(EventStatus::Waiting);
    waiting.player_dependency = Some("player wakes her".into());
    waiting.unresolved = vec!["wake at 12:00".into()];
    state
        .reconcile(
            &FactReview {
                events: vec![waiting.clone()],
                ..Default::default()
            },
            &committed,
            &["a".into()],
            "2026-10-14T11:30:00Z",
            2,
        )
        .unwrap();
    let open_snapshot = state.clone();

    // Transitioning to Invalidated without committed evidence fails.
    let mut no_evidence = EventUpdate::from(waiting.clone());
    no_evidence.status = EventStatus::Invalidated;
    no_evidence.unresolved.clear();
    no_evidence.player_dependency = None;
    no_evidence.evidence.clear();
    assert!(
        state
            .reconcile(
                &FactReview {
                    event_updates: vec![no_evidence],
                    ..Default::default()
                },
                &committed,
                &["a".into()],
                "2026-10-14T13:00:00Z",
                3,
            )
            .is_err()
    );
    assert_eq!(state, open_snapshot);

    // Valid transition to Invalidated with committed evidence and cleared player_dependency.
    let mut valid_invalidation = EventUpdate::from(waiting);
    valid_invalidation.status = EventStatus::Invalidated;
    valid_invalidation.changes = vec!["noon passed and she woke up".into()];
    valid_invalidation.unresolved.clear();
    valid_invalidation.player_dependency = None;
    valid_invalidation.evidence = vec![citation(2)];
    state
        .reconcile(
            &FactReview {
                event_updates: vec![valid_invalidation],
                ..Default::default()
            },
            &committed,
            &["a".into()],
            "2026-10-14T13:00:00Z",
            3,
        )
        .unwrap();
    assert_eq!(state.events[0].status, EventStatus::Invalidated);
    assert!(state.events[0].player_dependency.is_none());
    assert!(state.closed_unattempted().is_empty());

    // Invalidated event cannot be reopened or rewritten.
    let closed_snapshot = state.clone();
    let mut reopen = EventUpdate::from(state.events[0].clone());
    reopen.status = EventStatus::Active;
    reopen.evidence = vec![citation(2)];
    assert!(
        state
            .reconcile(
                &FactReview {
                    event_updates: vec![reopen],
                    ..Default::default()
                },
                &committed,
                &["a".into()],
                "2026-10-14T13:00:00Z",
                4,
            )
            .is_err()
    );
    assert_eq!(state, closed_snapshot);

    // closed_unattempted includes Completed and Interrupted, but excludes Invalidated.
    let mut completed = event(EventStatus::Completed);
    completed.id = "actual-completed".into();
    let mut interrupted = event(EventStatus::Interrupted);
    interrupted.id = "actual-interrupted".into();
    state
        .reconcile(
            &FactReview {
                events: vec![completed, interrupted],
                ..Default::default()
            },
            &committed,
            &["a".into()],
            "2026-10-14T13:00:00Z",
            4,
        )
        .unwrap();
    let unattempted_ids: Vec<_> = state
        .closed_unattempted()
        .into_iter()
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(
        unattempted_ids,
        vec!["actual-completed", "actual-interrupted"]
    );
}

#[test]
fn closed_events_reject_player_dependency_on_creation_and_update() {
    let committed = vec![(1, "start"), (2, "close")];
    for closed_status in [
        EventStatus::Completed,
        EventStatus::Interrupted,
        EventStatus::Invalidated,
    ] {
        let mut new_closed = event(closed_status);
        new_closed.player_dependency = Some("still waiting on player".into());
        assert!(
            CreativeState::default()
                .reconcile(
                    &FactReview {
                        events: vec![new_closed],
                        ..Default::default()
                    },
                    &committed,
                    &["a".into()],
                    "2026-10-14T10:00:00Z",
                    2,
                )
                .is_err()
        );

        let mut state = CreativeState::default();
        let mut waiting = event(EventStatus::Waiting);
        waiting.unresolved = vec!["pending choice".into()];
        waiting.player_dependency = Some("player chooses".into());
        state
            .reconcile(
                &FactReview {
                    events: vec![waiting.clone()],
                    ..Default::default()
                },
                &committed,
                &["a".into()],
                "2026-10-14T10:00:00Z",
                2,
            )
            .unwrap();
        let before = state.clone();
        let mut bad_close = EventUpdate::from(waiting);
        bad_close.status = closed_status;
        bad_close.unresolved.clear();
        // Forgot to clear player_dependency
        bad_close.evidence = vec![citation(2)];
        assert!(
            state
                .reconcile(
                    &FactReview {
                        event_updates: vec![bad_close],
                        ..Default::default()
                    },
                    &committed,
                    &["a".into()],
                    "2026-10-14T10:05:00Z",
                    3,
                )
                .is_err()
        );
        assert_eq!(state, before);
    }
}
