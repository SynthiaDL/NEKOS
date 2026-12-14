use super::*;
use crate::components::planning::drama::events::{
    ComedyBeatMode, ComedyOpening, RunningGag, RunningGagOrigin, RunningGagStatus,
    SelectedComedyBeat, StandaloneComedyKind,
};

use crate::planning_test_support::drama_writer_contracts;

#[test]
fn writer_projection_strips_gag_premise_and_internal_counters() {
    let mut state = DramaState::default();
    state.creative.selected_comedy_beat = Some(SelectedComedyBeat {
        id: "beat-1".into(),
        kind: StandaloneComedyKind::Escalation {
            gag_id: "gag-1".into(),
        },
        opening: ComedyOpening {
            mode: ComedyBeatMode::Closing,
            buildup: "escalate buildup".into(),
            punch: "punch".into(),
            aftershock: None,
            actors: vec!["a".into(), "b".into()],
            selection_actors: vec!["a".into(), "b".into()],
            unresolved: None,
            gag_premise: Some("secret premise".into()),
        },
    });
    state.creative.running_gag = Some(RunningGag {
        id: "gag-1".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "secret premise".into(),
        actors: vec!["a".into(), "b".into()],
        current_beat: 2,
        prior_beats: vec!["b1".into(), "b2".into()],
        pending_beat_review: true,
        pending_resolution: true,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 1,
    });
    let contracts = drama_writer_contracts();
    let value = serde_json::to_value(state.writer_projection(3, &contracts)).unwrap();
    assert!(value["comedy_beat"].is_object());
    assert_eq!(value["comedy_beat"]["kind"], "escalation");
    assert_eq!(value["comedy_beat"]["mode"], "closing");
    assert_eq!(value["comedy_beat"]["buildup"], "escalate buildup");
    assert_eq!(value["comedy_beat"]["punch"], "punch");
    assert!(value["comedy_beat"].get("aftershock").is_none());
    assert!(value["comedy_beat"].get("setup").is_none());
    assert!(value["comedy_beat"].get("foil_or_ally").is_none());
    assert!(value["comedy_beat"].get("key_line").is_none());
    assert!(value["comedy_beat"].get("new_details").is_none());
    assert!(value["comedy_beat"].get("unresolved").is_none());
    assert!(value["comedy_beat"].get("closing_beat").is_none());
    assert!(value["comedy_beat"].get("comic_mechanism").is_none());
    assert!(value["comedy_beat"].get("sample_line").is_none());
    assert!(value["comedy_beat"].get("gag_premise").is_none());
    assert!(value["comedy_beat"].get("gag_id").is_none());
    assert!(value.get("running_gag").is_none());
    assert!(value.get("current_beat").is_none());
    assert!(value.get("prior_beats").is_none());
}

#[test]
fn writer_projection_strips_backend_hook_event_facet_coupling_and_stale_rejection_metadata() {
    use crate::components::planning::{
        characterization::Chosen,
        drama::{
            Direction, DirectionCore, Impact, SelectedFacet, Selection,
            events::{
                Citation, Hook, HookStatus, Opening,
                SelectedPayoff,
            },
            realization::{Realization, Relationship, Scale},
        },
        proposals::{
            Proposal, ProposalContent, ProposalRejection, RejectionRecord, RejectionScope,
        },
    };

    let mut state = DramaState {
        activity_coupling: Some(ActivityCoupling {
            current_step: "WEAK_STEP_SHOULD_HIDE".into(),
            strong_coupling: false,
        }),
        ..DramaState::default()
    };
    let facet = SelectedFacet {
        id: "secret_facet_slug".into(),
        characters: vec!["a".into(), "b".into(), "c".into()],
        description: "FACET_DESC".into(),
        boundary: Some("FACET_BOUNDARY".into()),
        impact: Impact::SingleOrMultiBeat,
    };
    state.directions.push(Direction {
        core: DirectionCore {
            id: "secret-live-dir".into(),
            selections: vec![Selection {
                actor: "a".into(),
                facet: facet.clone(),
                characterization: Some(Chosen {
                    id: "secret:char:id".into(),
                    characterization: "CHAR_TEXT".into(),
                }),
                stays_in: Some("客厅".into()),
                realization: Realization {
                    scale: Scale::SingleBeat,
                    relationship: Relationship::Solo,
                },
            }],
            created_turn: 4,
            created_at: "2026-09-03T12:00:00+09:00".into(),
            status: Status::Pending,
            evidence: vec![],
            reason: "drawn".into(),
        },
        opening: Some(ComedyOpening {
            mode: ComedyBeatMode::Closing,
            buildup: "comedy buildup".into(),
            punch: "punchline".into(),
            aftershock: None,
            actors: vec!["a".into()],
            selection_actors: vec!["a".into()],
            unresolved: None,
            gag_premise: None,
        }),
    });
    state.directions.push(Direction {
        core: DirectionCore {
            id: "secret-paused-dir".into(),
            selections: vec![Selection {
                actor: "b".into(),
                facet,
                characterization: None,
                stays_in: None,
                realization: Realization {
                    scale: Scale::SingleBeat,
                    relationship: Relationship::Solo,
                },
            }],
            created_turn: 2,
            created_at: "2026-09-03T11:50:00+09:00".into(),
            status: Status::Paused,
            evidence: vec![],
            reason: "paused".into(),
        },
        opening: None,
    });
    state.creative.hooks.push(Hook {
        id: "hook-payoff-2".into(),
        detail: "PAYOFF_DETAIL".into(),
        earliest_time: None,
        status: HookStatus::Ready,
        evidence: vec![Citation { turn: 2 }],
        ready_since: Some(3),
        payoff_backoff_until_turn: Some(4),
        payoff_miss_count: 1,
        created_turn: 2,
        created_at: "2026-09-03T11:50:00+09:00".into(),
    });
    state.creative.selected_payoff = Some(SelectedPayoff {
        hook_id: "hook-payoff-2".into(),
        opening: Opening {
            cue: "PAYOFF_CUE".into(),
            actors: vec!["a".into()],
            selection_actors: vec!["a".into()],
        },
    });
    state.creative.proposal_rejections = vec![
        RejectionRecord {
            turn: 1,
            sources: vec!["audit:stale".into()],
            rejection: ProposalRejection {
                proposal_ref: "payoff:dead-hook:turn-1".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "STALE_PREMISE".into(),
                basis: "STALE_BASIS".into(),
            },
            original: Proposal {
                reference: "payoff:dead-hook:turn-1".into(),
                content: ProposalContent::Payoff {
                    hook_id: "dead-hook".into(),
                    opening: Opening {
                        cue: "old".into(),
                        actors: vec!["a".into()],
                        selection_actors: vec!["a".into()],
                    },
                },
            },
        },
        RejectionRecord {
            turn: 3,
            sources: vec!["SECRET_AUDIT_SOURCE".into()],
            rejection: ProposalRejection {
                proposal_ref: "payoff:hook-payoff-2:turn-3".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "ACTIVE_HOOK_PREMISE".into(),
                basis: "ACTIVE_HOOK_BASIS".into(),
            },
            original: Proposal {
                reference: "payoff:hook-payoff-2:turn-3".into(),
                content: ProposalContent::Payoff {
                    hook_id: "hook-payoff-2".into(),
                    opening: Opening {
                        cue: "old".into(),
                        actors: vec!["a".into()],
                        selection_actors: vec!["a".into()],
                    },
                },
            },
        },
    ];

    let contracts = drama_writer_contracts();
    let value = serde_json::to_value(state.writer_projection(4, &contracts)).unwrap();
    let text = value.to_string();

    // Expected factual & creative guidance remains visible.
    assert_eq!(value["directions_by_actor"][0]["facet"]["description"], "FACET_DESC");
    assert_eq!(value["directions_by_actor"][0]["facet"]["boundary"], "FACET_BOUNDARY");
    assert_eq!(value["directions_by_actor"][0]["characterization"], "CHAR_TEXT");
    assert!(value["directions_by_actor"][0].get("opening").is_none());
    assert_eq!(value["direction_openings"][0]["buildup"], "comedy buildup");
    assert_eq!(value["direction_openings"][0]["punch"], "punchline");
    assert!(value["direction_openings"][0].get("unresolved").is_none());
    assert!(value["direction_openings"][0].get("new_details").is_none());
    assert_eq!(value["suspended_directions"], serde_json::json!([["b"]]));
    assert!(value.get("optional_setups").is_none());
    assert_eq!(
        value["payoff"],
        serde_json::json!({"premise": "PAYOFF_DETAIL", "cue": "PAYOFF_CUE", "actors": ["a"]})
    );
    assert!(value.get("payoff_opening").is_none());
    assert_eq!(value["proposal_rejections"].as_array().unwrap().len(), 1);
    assert_eq!(value["proposal_rejections"][0]["faulty_premise"], "ACTIVE_HOOK_PREMISE");
    assert!(value.get("activity_coupling").is_none());
    assert!(value.get("actual_events").is_none());
    assert!(value.get("paused_events").is_none());

    // Backend metadata, event ledger summaries, IDs, conditions, weak coupling, and stale rejections stay stripped.
    for forbidden in [
        "secret_facet_slug",
        "secret:char:id",
        "secret-live-dir",
        "secret-paused-dir",
        "secret_event_id",
        "secret-source-dir",
        "EVENT_CAUSE",
        "EVENT_MATTER",
        "EVENT_CHANGE",
        "EVENT_UNRESOLVED",
        "actual_events",
        "paused_events",
        "SECRET_SETUP_TRIGGER",
        "SECRET_PAYOFF_TRIGGER",
        "WEAK_STEP_SHOULD_HIDE",
        "STALE_PREMISE",
        "SECRET_AUDIT_SOURCE",
        "payoff_backoff_until_turn",
        "payoff_miss_count",
        "ready_since",
        "trigger_window",
        "selection_actors",
        "source_direction",
        "proposal_ref",
        "direction_id",
        "characters",
        "impact",
    ] {
        assert!(
            !text.contains(forbidden),
            "WriterBrief unexpectedly contains {forbidden}: {text}"
        );
    }

    // Strong coupling IS projected when active.
    state.activity_coupling.as_mut().unwrap().strong_coupling = true;
    let strong_value = serde_json::to_value(state.writer_projection(4, &contracts)).unwrap();
    assert_eq!(strong_value["activity_coupling"]["strong_coupling"], true);
    assert_eq!(
        strong_value["activity_coupling"]["current_step"],
        "WEAK_STEP_SHOULD_HIDE"
    );
}

#[test]
fn writer_projection_omits_empty_state_and_assembles_conditional_contract_clauses() {
    use crate::components::planning::drama::{
        Direction, DirectionCore, Impact, SelectedFacet, Selection,
        realization::{Realization, Relationship, Scale},
    };
    let contracts = drama_writer_contracts();
    let empty = DramaState::default();
    assert!(empty.writer_projection(1, &contracts).is_none());

    let make_dir = |id: &str,
                    actor: &str,
                    created_turn: usize,
                    status: Status,
                    scale: Scale,
                    stays: Option<&str>| Direction {
        core: DirectionCore {
            id: id.into(),
            created_turn,
            created_at: "2026-09-05T10:00:00+09:00".into(),
            reason: "r".into(),
            status,
            evidence: vec![],
            selections: vec![Selection {
                actor: actor.into(),
                facet: SelectedFacet {
                    id: "f".into(),
                    characters: vec![actor.into()],
                    impact: Impact::SingleOrMultiBeat,
                    description: "desc".into(),
                    boundary: None,
                },
                realization: Realization {
                    scale,
                    relationship: Relationship::Solo,
                },
                characterization: None,
                stays_in: stays.map(str::to_owned),
            }],
        },
        opening: None,
    };

    // New single_beat without stays_in or suspended/replaced: only matching clauses appear.
    let mut single_only = DramaState::default();
    single_only
        .directions
        .push(make_dir("d1", "a", 3, Status::Pending, Scale::SingleBeat, None));
    let single_json =
        serde_json::to_value(single_only.writer_projection(3, &contracts)).unwrap();
    let c1 = single_json["contract"].as_str().unwrap();
    assert!(c1.contains(&contracts.base_with_directions));
    assert!(c1.contains(&contracts.new_single_beat));
    assert!(!c1.contains(&contracts.stays_in));
    assert!(!c1.contains(&contracts.new_multi_beat));
    assert!(!c1.contains(&contracts.old_single_beat));
    assert!(!c1.contains(&contracts.suspended_or_replaced));

    // New multi_beat with stays_in + old single_beat + suspended direction: all matching clauses appear.
    let mut mixed = DramaState::default();
    mixed
        .directions
        .push(make_dir("d1", "a", 4, Status::Pending, Scale::MultiBeat, Some("客厅")));
    mixed
        .directions
        .push(make_dir("d2", "b", 2, Status::Pending, Scale::SingleBeat, None));
    mixed
        .directions
        .push(make_dir("d3", "c", 1, Status::Paused, Scale::SingleBeat, None));
    let mixed_json = serde_json::to_value(mixed.writer_projection(4, &contracts)).unwrap();
    let c2 = mixed_json["contract"].as_str().unwrap();
    assert!(c2.contains(&contracts.base_with_directions));
    assert!(c2.contains(&contracts.stays_in));
    assert!(c2.contains(&contracts.new_multi_beat));
    assert!(c2.contains(&contracts.old_single_beat));
    assert!(c2.contains(&contracts.suspended_or_replaced));
    assert!(!c2.contains(&contracts.new_single_beat));
}
