use super::support::citation;
use nekos::components::planning::drama::events::CreativeState;
use nekos::components::planning::drama::events::FactReview;
use nekos::components::planning::drama::events::HookCandidate;
use nekos::components::planning::drama::events::HookProposals;
use nekos::components::planning::drama::events::HookReview;
use nekos::components::planning::drama::events::HookStatus;

#[test]
fn accepted_setup_hooks_start_established_and_survive_omitted_review() {
    let committed = vec![(1, "ball shell"), (2, "quiet tea")];
    let mut state = CreativeState::default();
    state
        .accept_hooks(
            &HookProposals::new(vec![HookCandidate {
                detail: "existing shell".into(),
                evidence: citation(1),
                earliest_time: None,
            }])
            .check(&[1], [1], 1)
            .unwrap(),
            1,
            "test-seed",
            2,
            "2026-10-14T10:00:00Z",
        )
        .unwrap();
    assert_eq!(state.hooks[0].status, HookStatus::Established);
    assert_eq!(state.hooks[0].evidence, vec![citation(1)]);
    assert_eq!(state.active_hook_count(Some("2026-10-14T10:00:00Z")), 1);

    state
        .reconcile(&FactReview::default(), &committed, "2026-10-14T10:05:00Z", 3)
        .unwrap();
    assert_eq!(state.hooks[0].status, HookStatus::Established);
    assert_eq!(state.active_hook_count(Some("2026-10-14T10:05:00Z")), 1);
}

#[test]
fn hook_created_at_roundtrips_and_invalid_timestamp_is_rejected() {
    let mut state = CreativeState::default();
    assert!(
        state
            .accept_hooks(
                &HookProposals::new(vec![HookCandidate {
                    detail: "shell".into(),
                    evidence: citation(1),
                    earliest_time: None,
                }])
                .check(&[1], [1], 1)
                .unwrap(),
                1,
                "test-seed",
                2,
                "not-a-timestamp"
            )
            .is_err()
    );
    assert!(state.hooks.is_empty());

    state
        .accept_hooks(
            &HookProposals::new(vec![HookCandidate {
                detail: "shell".into(),
                evidence: citation(1),
                earliest_time: None,
            }])
            .check(&[1], [1], 1)
            .unwrap(),
            1,
            "test-seed",
            2,
            "2026-10-14T10:00:00Z",
        )
        .unwrap();
    let mut world = nekos::components::planning::state::PlanningState::default();
    world.drama.as_mut().unwrap().creative = state;
    let stored = serde_json::to_string(&world).unwrap();
    let decoded = nekos::components::planning::state::PlanningState::decode(&stored).unwrap();
    assert_eq!(decoded.as_state(), &world);
    assert_eq!(
        decoded.drama.as_ref().unwrap().creative.hooks[0].created_at,
        "2026-10-14T10:00:00Z"
    );
}

#[test]
fn invalidated_and_recovered_hooks_cannot_be_reopened() {
    let committed = vec![(1, "wake me at noon"), (2, "already 13:00 and she woke up")];
    let mut state = CreativeState::default();
    state
        .accept_hooks(
            &HookProposals::new(vec![HookCandidate {
                detail: "noon nap reminder".into(),
                evidence: citation(1),
                earliest_time: None,
            }])
            .check(&[1], [1], 1)
            .unwrap(),
            1,
            "test-seed",
            2,
            "2026-10-14T11:30:00Z",
        )
        .unwrap();
    let id = state.hooks[0].id.clone();
    state
        .reconcile(
            &FactReview {
                hooks: vec![HookReview {
                    id: id.clone(),
                    status: HookStatus::Invalidated,
                    evidence: vec![citation(2)],
                }],
                ..Default::default()
            },
            &committed,
            "2026-10-14T13:00:00Z",
            3,
        )
        .unwrap();
    assert_eq!(state.hooks[0].status, HookStatus::Invalidated);
    let closed = state.clone();
    assert!(
        state
            .reconcile(
                &FactReview {
                    hooks: vec![HookReview {
                        id,
                        status: HookStatus::Ready,
                        evidence: vec![citation(2)],
                    }],
                    ..Default::default()
                },
                &committed,
                "2026-10-14T13:05:00Z",
                4,
            )
            .is_err()
    );
    assert_eq!(state, closed);
}

#[test]
fn evidence_accepts_escaped_or_paraphrased_text_but_requires_committed_turn() {
    let committed = vec![(1, "line one\nline two")];
    let committed_turns = committed.iter().map(|(turn, _)| *turn);
    let checked = HookProposals::new(vec![HookCandidate {
        detail: "committed detail".into(),
        evidence: citation(1),
        earliest_time: None,
    }])
    .check(&[1], committed_turns.clone(), 5)
    .unwrap();
    assert_eq!(checked.candidates().len(), 1);
    assert!(
        HookProposals::new(vec![HookCandidate {
            detail: "uncommitted detail".into(),
            evidence: citation(2),
            earliest_time: None,
        }])
        .check(&[1, 2], committed_turns, 5)
        .is_err()
    );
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
