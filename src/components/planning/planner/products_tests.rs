use super::*;
use crate::components::context::StoryContext;
use crate::components::planning::proposals::{ProposalRejection, RejectionScope, Rejections};
use crate::components::planning::{background::BackgroundUpdate, drama::events::*};
use crate::components::turns::PreparedTurn;
use crate::components::writing::TurnDraft;
use nekos_contracts::persistence::Session;

const NOW: &str = "2026-10-20T12:00:00Z";

use crate::planning_test_support::drama_writer_contracts;

fn plan_with_state(at: &str, state: PlanningState) -> PlannedWorld {
    PlannedWorld::new(
        StoredPlanningState::new(state).check().unwrap(),
        WorldInputs::from_background(BackgroundUpdate {
            target_time: at.into(),
            foreground: vec!["a".into()],
            updates: vec![],
            visible: vec![],
            offscreen_exits: vec![],
        })
        .with_timing(NOW, at),
        WriterContracts {
            drama: Some(drama_writer_contracts()),
            environment: None,
            wish: None,
            relationship: None,
        },
        vec![3, 6, 12],
    )
}

fn plan(at: &str) -> PlannedWorld {
    plan_with_state(
        at,
        PlanningState {
            through_time: Some(at.into()),
            ..PlanningState::default()
        },
    )
}

#[test]
fn feedback_updates_views_and_commit_without_modifying_original_plan_or_facts() {
    let mut state = PlanningState {
        through_time: Some(NOW.into()),
        ..PlanningState::default()
    };
    let drama = state.drama.as_mut().unwrap();
    drama.creative.hooks.push(Hook {
        id: "hook".into(),
        detail: "established detail".into(),
        earliest_time: None,
        status: HookStatus::Ready,
        evidence: vec![Citation { turn: 2 }],
        ready_since: Some(3),
        payoff_backoff_until_turn: None,
        payoff_miss_count: 0,
        created_turn: 2,
        created_at: NOW.into(),
    });
    drama.creative.selected_payoff = Some(SelectedPayoff {
        hook_id: "hook".into(),
        opening: Opening {
            cue: "rejected opening".into(),
            actors: vec!["a".into()],
            selection_actors: vec!["a".into()],
        },
    });
    let plan = plan_with_state(NOW, state);
    let original = plan.snapshot.clone();
    let mut review = PlanReview::new(Some(plan.clone()), 3);
    let mut another_review = PlanReview::new(Some(plan.clone()), 3);
    let checked = Rejections::new(vec![ProposalRejection {
        proposal_ref: "payoff:hook:turn-3".into(),
        scope: RejectionScope::CurrentProposal,
        faulty_premise: "incorrect premise".into(),
        basis: "established evidence".into(),
    }])
    .check(review.proposals(), true)
    .unwrap();
    assert!(another_review.merge_feedback("audit", &checked).is_err());
    assert!(another_review.rejections().is_empty());
    review.merge_feedback("audit", &checked).unwrap();
    review.refresh();
    review.refresh();
    for view in [
        serde_json::to_string(&review.writing_view().unwrap()).unwrap(),
        serde_json::to_string(&review.review_view()).unwrap(),
    ] {
        assert!(!view.contains("rejected opening"));
    }
    assert_eq!(plan.snapshot, original);
    let (reviewed, records) = review.into_parts();
    assert_eq!(records.len(), 1);
    let document = reviewed.unwrap().into_commit().into_document().unwrap();
    let committed: PlanningState = document.decode(PlanningState::VERSION).unwrap();
    let creative = &committed.drama.unwrap().creative;
    let before = &original.as_state().drama.as_ref().unwrap().creative;
    assert_eq!(creative.hooks.len(), before.hooks.len());
    assert_eq!(creative.hooks[0].detail, before.hooks[0].detail);
    assert_eq!(creative.hooks[0].earliest_time, before.hooks[0].earliest_time);
    assert_eq!(creative.hooks[0].evidence, before.hooks[0].evidence);
    assert_eq!(creative.hooks[0].status, before.hooks[0].status);
    // Repeated refresh() must apply CurrentProposal payoff backoff idempotently once.
    assert_eq!(creative.hooks[0].payoff_miss_count, 1);
    assert_eq!(creative.hooks[0].payoff_backoff_until_turn, Some(6));
    assert!(creative.selected_payoff.is_none());
    assert_eq!(creative.proposal_rejections.len(), 1);
}

#[test]
fn plan_review_repetition_view_projects_pending_running_gag_and_excludes_ended_and_metadata() {
    let mut state = PlanningState {
        through_time: Some(NOW.into()),
        ..PlanningState::default()
    };
    let drama = state.drama.as_mut().unwrap();
    drama.creative.running_gag = Some(RunningGag {
        id: "gag-live".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "LIVE_GAG_PREMISE".into(),
        actors: vec!["a".into()],
        current_beat: 2,
        prior_beats: vec!["beat-1".into(), "beat-2".into()],
        pending_beat_review: true,
        pending_resolution: true,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 1,
    });
    drama.creative.ended_running_gags.push(RunningGag {
        id: "gag-ended".into(),
        origin: RunningGagOrigin::FacetComedy,
        premise: "ENDED_GAG_PREMISE".into(),
        actors: vec!["a".into()],
        current_beat: 1,
        prior_beats: vec!["ended-beat".into()],
        pending_beat_review: false,
        pending_resolution: false,
        status: RunningGagStatus::Resolved,
        end_reason: Some("ENDED_GAG_REASON".into()),
        source_turn: 1,
    });
    let plan = plan_with_state(NOW, state.clone());

    let review = PlanReview::new(Some(plan), 3);
    let view = review.repetition_view().expect("active running gag view");
    let json = serde_json::to_value(&view).unwrap();
    let serialized = json.to_string();
    assert_eq!(json["active_running_gag"]["id"], "gag-live");
    assert_eq!(json["active_running_gag"]["premise"], "LIVE_GAG_PREMISE");
    assert_eq!(json["active_running_gag"]["actors"], serde_json::json!(["a"]));
    assert_eq!(json["active_running_gag"]["next_beat"], 3);
    assert_eq!(json["active_running_gag"]["closing_beat"], true);
    assert_eq!(
        json["active_running_gag"]["prior_beats"],
        serde_json::json!(["beat-1", "beat-2"])
    );
    for forbidden in [
        "origin",
        "source_turn",
        "ended_running_gags",
        "gag-ended",
        "ENDED_GAG_PREMISE",
        "ENDED_GAG_REASON",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "repetition_view must exclude `{forbidden}`: {serialized}"
        );
    }

    state
        .drama
        .as_mut()
        .unwrap()
        .creative
        .running_gag
        .as_mut()
        .unwrap()
        .pending_beat_review = false;
    let inactive = PlanReview::new(Some(plan_with_state(NOW, state)), 3);
    assert!(inactive.repetition_view().is_none());
}

#[test]
fn turn_completion_checks_timeline_and_preserves_planning_document() {
    let context = StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "player".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: None,
            context_revision: 0,
        },
        current_time: NOW.into(),
        scene_context: String::new(),
        transcript: vec![],
    };
    let draft = TurnDraft::new(2, "a: hello".into())
        .check("player")
        .unwrap();
    assert!(
        StoredPlanningState::new(PlanningState {
            through_time: Some("invalid".into()),
            ..PlanningState::default()
        })
        .check()
        .is_err()
    );
    assert!(
        PreparedTurn::new(&context, draft.clone(), Some(plan("2026-10-20T11:59:00Z"))).is_err()
    );
    for (planned, expected_end) in [
        (None, "2026-10-20T12:02:00Z"),
        (Some(plan(NOW)), "2026-10-20T12:02:00Z"),
        (Some(plan("2026-10-20T12:10:00Z")), "2026-10-20T12:12:00Z"),
    ] {
        let original = planned.as_ref().map(|p| p.snapshot.as_state().clone());
        let prepared = PreparedTurn::new(&context, draft.clone(), planned).unwrap();
        assert_eq!(prepared.end_time(), expected_end);
        assert_eq!(prepared.draft(), &draft);
        let decoded = prepared.world_snapshot().map(|p| {
            p.clone()
                .into_document()
                .unwrap()
                .decode::<PlanningState>(PlanningState::VERSION)
                .unwrap()
        });
        assert_eq!(decoded, original);
    }
}
