use super::support::{citation, event};
use nekos::components::planning::drama::events::ActualEvent;
use nekos::components::planning::drama::events::CreativeState;
use nekos::components::planning::drama::events::EventStatus;
use nekos::components::planning::drama::events::EventUpdate;
use nekos::components::planning::drama::events::FactReview;
use strum::VariantArray;

#[test]
#[allow(clippy::too_many_lines)]
fn paused_activity_preserves_requests_resumes_with_evidence_and_closes_normally() {
    let committed = vec![
        (1, "playing".into()),
        (2, "handed back rope".into()),
        (3, "playing again".into()),
        (4, "stopped".into()),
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
                &[(1, "ball".into())],
                &["a".into()],
                "2026-10-14T10:00:00Z",
                2,
            )
            .unwrap();
        let mut world = nekos::components::planning::world::WorldState::default();
        world.drama.as_mut().unwrap().creative = state;
        let stored = serde_json::to_string(&world).unwrap();
        assert_eq!(
            nekos::components::planning::world::WorldState::decode(&stored).unwrap(),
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
                &[(1, "ball".into())],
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
    let committed = vec![(1, "ball".into())];
    let r = FactReview {
        event_updates: vec![],
        events: vec![event(EventStatus::Active)],
        hooks: vec![],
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
    let committed = vec![(1, "ball".into()), (2, "retrieved ball".into())];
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
    let committed = vec![(1, "line one\nline two".into())];
    citation(1).validate(&committed).unwrap();
    citation(1).validate(&committed).unwrap();
    assert!(citation(2).validate(&committed).is_err());
    citation(1).validate(&committed).unwrap();
    let mut topology = nekos::components::planning::drama::topology::State::default();
    topology
        .refresh(
            &[nekos::components::planning::drama::topology::Turn {
                turn: 1,
                scenes: vec![],
                structures: vec![nekos::components::planning::drama::topology::Structure {
                    interaction: nekos::components::planning::drama::topology::StructureKind::Dyadic {
                        duration: nekos::components::planning::drama::topology::ActivityDuration::Estimated(
                            nekos::components::planning::drama::topology::Duration {
                                estimate: nekos::components::planning::drama::topology::Estimate {
                                    shortest: nekos::components::planning::drama::topology::Span::FewMinutes,
                                    longest: nekos::components::planning::drama::topology::Span::QuarterHour,
                                },
                                basis: nekos::components::planning::drama::topology::DurationBasis::CommonSense,
                            },
                        ),
                        since: None,
                    },
                    participants: vec!["a".into(), "b".into()],
                    initiators: vec!["a".into()],
                    matter: "line one\\nline two".into(),
                }],
            }],
            &committed,
            &["a".into(), "b".into()],
        )
        .unwrap();
}
