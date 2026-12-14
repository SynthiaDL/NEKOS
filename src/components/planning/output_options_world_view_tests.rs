use super::super::{
    background::OffscreenActorState,
    drama::{
        Appearance, AppearanceBatch, Direction, DirectionCore, Selection, Status,
        events::{
            ComedyBeatMode, ComedyOpening, Hook, HookStatus, Opening, RunningGag,
            RunningGagOrigin, RunningGagStatus, SelectedComedyBeat, SelectedPayoff,
            StandaloneComedyKind,
        },
        realization::{Realization, Relationship, Scale},
    },
    proposals::RejectionRecord,
    state::PlanningState,
};

#[test]
fn options_world_view_excludes_offscreen_locations_directions_hooks_payoffs_and_counters() {
    let config = crate::planning_test_support::drama_config();
    let facets = config.facets();

    let mut state = PlanningState::default();
    state.background.foreground = vec!["巧克力".into(), "香草".into()];
    state.background.actors.insert(
        "红豆".into(),
        OffscreenActorState::new(
            "SECRET_PRIVATE_ROOM",
            "SECRET_OFFSCREEN_ACTION",
            "2026-10-01T08:00:00Z",
        ),
    );

    let drama = state.drama.as_mut().unwrap();
    drama.pressure = 99.5;
    drama.cooldown_remaining = 4;
    drama.appearances_through_turn = 7;
    drama.appearances.push(AppearanceBatch {
        turn: 7,
        facets: vec![Appearance {
            actor: "巧克力".into(),
            facet_id: facets[0].id.clone(),
        }],
    });

    drama.directions.push(Direction {
        core: DirectionCore {
            id: "SECRET_DIR_ID".into(),
            selections: vec![Selection {
                actor: "巧克力".into(),
                facet: (&facets[0]).into(),
                characterization: Some(crate::components::planning::characterization::Chosen {
                    id: "SECRET_CHAR_ID".into(),
                    characterization: "SECRET_CHARACTERIZATION".into(),
                }),
                stays_in: Some("厨房".into()),
                realization: Realization {
                    scale: Scale::SingleBeat,
                    relationship: Relationship::Solo,
                },
            }],
            created_turn: 3,
            created_at: "2026-09-06T08:00:00+09:00".into(),
            status: Status::Pending,
            evidence: vec![],
            reason: "SECRET_DIRECTION_REASON".into(),
        },
        opening: Some(ComedyOpening {
            mode: ComedyBeatMode::Volley,
            buildup: "SECRET_OPENING_BUILDUP".into(),
            punch: "SECRET_OPENING_PUNCH".into(),
            aftershock: Some("香草".into()),
            actors: vec!["巧克力".into()],
            selection_actors: vec!["巧克力".into()],
            unresolved: Some("SECRET_OPENING_UNRESOLVED".into()),
            gag_premise: Some("SECRET_GAG_PREMISE".into()),
        }),
    });

    drama.creative.hooks.push(Hook {
        id: "SECRET_HOOK_ID".into(),
        detail: "SECRET_HOOK_DETAIL".into(),
        earliest_time: None,
        status: HookStatus::Ready,
        evidence: vec![],
        ready_since: Some(2),
        payoff_backoff_until_turn: None,
        payoff_miss_count: 0,
        created_turn: 1,
        created_at: "2026-09-03T08:00:00+09:00".into(),
    });

    drama.creative.selected_payoff = Some(SelectedPayoff {
        hook_id: "SECRET_HOOK_ID".into(),
        opening: Opening {
            cue: "SECRET_PAYOFF_CUE".into(),
            actors: vec!["香草".into()],
            selection_actors: vec!["香草".into()],
        },
    });

    drama.creative.selected_comedy_beat = Some(SelectedComedyBeat {
        id: "SECRET_BEAT_ID".into(),
        kind: StandaloneComedyKind::Reactive,
        opening: ComedyOpening {
            mode: ComedyBeatMode::Closing,
            buildup: "SECRET_BEAT_BUILDUP".into(),
            punch: "SECRET_BEAT_PUNCH".into(),
            aftershock: Some("巧克力".into()),
            actors: vec!["香草".into()],
            selection_actors: vec![],
            unresolved: None,
            gag_premise: None,
        },
    });

    drama.creative.running_gag = Some(RunningGag {
        id: "SECRET_GAG_ID".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "SECRET_RUNNING_GAG".into(),
        actors: vec!["巧克力".into()],
        current_beat: 2,
        prior_beats: vec!["SECRET_PRIOR_BEAT".into()],
        pending_beat_review: false,
        pending_resolution: false,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 1,
    });

    drama.creative.proposal_rejections.push(RejectionRecord {
        turn: 2,
        sources: vec!["audit:general".into()],
        rejection: crate::components::planning::proposals::ProposalRejection {
            proposal_ref: "SECRET_REJECTION_REF".into(),
            scope: crate::components::planning::proposals::RejectionScope::CurrentProposal,
            faulty_premise: "SECRET_FAULTY_PREMISE".into(),
            basis: "SECRET_REJECTION_BASIS".into(),
        },
        original: crate::components::planning::proposals::Proposal {
            reference: "SECRET_REJECTION_REF".into(),
            content: crate::components::planning::proposals::ProposalContent::Payoff {
                hook_id: "SECRET_HOOK_ID".into(),
                opening: Opening {
                    cue: "SECRET_PAYOFF_CUE".into(),
                    actors: vec!["香草".into()],
                    selection_actors: vec!["香草".into()],
                },
            },
        },
    });

    let view = state.options_view();
    let json_value = serde_json::to_value(&view).unwrap();
    let serialized = serde_json::to_string(&json_value).unwrap();

    assert_eq!(
        json_value,
        serde_json::json!({
            "foreground": ["巧克力", "香草"],
        })
    );

    for forbidden_key in [
        "actors",
        "actual_events",
        "paused_events",
        "location",
        "directions",
        "opening",
        "selected_comedy_beat",
        "running_gag",
        "hooks",
        "trigger_window",
        "payoff",
        "selected_payoff",
        "proposal_rejections",
        "pressure",
        "cooldown_remaining",
        "appearances",
        "source_direction",
        "evidence",
        "cause",
        "changes",
        "player_dependency",
    ] {
        assert!(
            !serialized.contains(&format!("\"{forbidden_key}\"")),
            "forbidden key {forbidden_key} leaked into {serialized}"
        );
        assert!(
            json_value.get(forbidden_key).is_none(),
            "top-level key {forbidden_key} leaked"
        );
    }

    for secret in [
        "SECRET_PRIVATE_ROOM",
        "SECRET_OFFSCREEN_ACTION",
        "SECRET_DIR_ID",
        "SECRET_CHAR_ID",
        "SECRET_CHARACTERIZATION",
        "SECRET_DIRECTION_REASON",
        "SECRET_OPENING_BUILDUP",
        "SECRET_OPENING_PUNCH",
        "SECRET_GAG_PREMISE",
        "SECRET_HOOK_ID",
        "SECRET_HOOK_DETAIL",
        "SECRET_TRIGGER_WINDOW",
        "SECRET_PAYOFF_CUE",
        "SECRET_BEAT_ID",
        "SECRET_BEAT_BUILDUP",
        "SECRET_BEAT_PUNCH",
        "SECRET_GAG_ID",
        "SECRET_RUNNING_GAG",
        "SECRET_PRIOR_BEAT",
        "SECRET_REJECTION_REF",
        "SECRET_FAULTY_PREMISE",
        "SECRET_SRC_DIR_OLD",
        "SECRET_SRC_DIR_NEW",
        "SECRET_EVENT_CAUSE",
        "SECRET_EVENT_CHANGE",
        "SECRET_PLAYER_DEP",
        "evt-old",
        "evt-new",
        "evt-paused-old",
        "evt-paused-new",
        "evt-completed",
        "询问今天新蛋糕的试吃安排",
        "收起订购表单",
    ] {
        assert!(
            !serialized.contains(secret),
            "secret {secret} leaked into {serialized}"
        );
    }
}
