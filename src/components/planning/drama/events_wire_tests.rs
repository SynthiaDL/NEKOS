use super::*;
use serde_json::json;

#[test]
fn comedy_review_checks_wire_verdict_before_deriving_it_from_issues() {
    let accepted = json!({"requires_revision":false,"issues":[]});
    let review = serde_json::from_value::<ComedyReview>(accepted.clone())
        .unwrap()
        .check()
        .unwrap();
    assert!(!review.requires_revision());
    assert_eq!(serde_json::to_value(review).unwrap(), accepted);
    assert!(
        serde_json::from_value::<ComedyReview>(json!({"requires_revision":true,"issues":[]}))
            .unwrap()
            .check()
            .is_err()
    );
    let revised = json!({"requires_revision":true,"issues":[{"actor":"a","issue":"contradiction","required_change":"repair"}]});
    let review = serde_json::from_value::<ComedyReview>(revised.clone())
        .unwrap()
        .check()
        .unwrap();
    assert!(review.requires_revision());
    assert_eq!(serde_json::to_value(review).unwrap(), revised);
}

#[test]
fn payoff_wire_preserves_pair_and_rejects_partial_selection() {
    let mut wire = serde_json::to_value(CreativeState::default()).unwrap();
    wire["selected_payoff"] = json!("hook");
    assert!(serde_json::from_value::<CreativeState>(wire.clone()).is_err());
    wire["payoff_opening"] = json!({"cue":"begin","actors":["a"],"selection_actors":["a"]});
    let state: CreativeState = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(state.selected_payoff.as_ref().unwrap().hook_id, "hook");
    assert_eq!(serde_json::to_value(state).unwrap(), wire);
    let mut legacy_beginning = wire.clone();
    legacy_beginning["payoff_opening"] =
        json!({"beginning":"begin","actors":["a"],"selection_actors":["a"]});
    assert!(serde_json::from_value::<CreativeState>(legacy_beginning).is_err());
    let mut legacy_new_details = wire.clone();
    legacy_new_details["payoff_opening"] =
        json!({"cue":"begin","new_details":[],"actors":["a"],"selection_actors":["a"]});
    assert!(serde_json::from_value::<CreativeState>(legacy_new_details).is_err());
    wire["selected_payoff"] = json!(null);
    assert!(serde_json::from_value::<CreativeState>(wire).is_err());
}

#[test]
fn turn_tone_verdict_enforces_strict_tone_category_schema() {
    let valid_riff = json!({
        "interaction_targets": [], "tone_category": "riffable"
    });
    let verdict: TurnToneVerdict = serde_json::from_value(valid_riff).unwrap();
    assert_eq!(verdict.tone_category, TurnToneCategory::Riffable);
    assert!(verdict.tone_category.allows_reactive_comedy());
    assert!(verdict.tone_category.allows_facet_comedy());
    assert!(verdict.tone_category.blocks_environment());
    assert!(verdict.tone_category.blocks_wish());

    let valid_banter: TurnToneVerdict =
        serde_json::from_value(json!({"interaction_targets": [], "tone_category": "light_banter"}))
            .unwrap();
    assert_eq!(valid_banter.tone_category, TurnToneCategory::LightBanter);
    assert!(!valid_banter.tone_category.allows_reactive_comedy());
    assert!(valid_banter.tone_category.allows_facet_comedy());
    assert!(valid_banter.tone_category.blocks_environment());
    assert!(valid_banter.tone_category.blocks_wish());

    let valid_comfort: TurnToneVerdict = serde_json::from_value(
        json!({"interaction_targets": [], "tone_category": "quiet_comfort"}),
    )
    .unwrap();
    assert!(!valid_comfort.tone_category.allows_reactive_comedy());
    assert!(!valid_comfort.tone_category.allows_facet_comedy());
    assert!(!valid_comfort.tone_category.blocks_environment());
    assert!(!valid_comfort.tone_category.blocks_wish());

    let valid_intimacy: TurnToneVerdict = serde_json::from_value(
        json!({"interaction_targets": [], "tone_category": "romantic_intimacy"}),
    )
    .unwrap();
    assert!(!valid_intimacy.tone_category.allows_reactive_comedy());
    assert!(!valid_intimacy.tone_category.allows_facet_comedy());
    assert!(valid_intimacy.tone_category.blocks_environment());
    assert!(valid_intimacy.tone_category.blocks_wish());

    let valid_serious: TurnToneVerdict = serde_json::from_value(
        json!({"interaction_targets": [], "tone_category": "serious_coordination"}),
    )
    .unwrap();
    assert!(!valid_serious.tone_category.allows_reactive_comedy());
    assert!(!valid_serious.tone_category.allows_facet_comedy());
    assert!(valid_serious.tone_category.blocks_environment());
    assert!(valid_serious.tone_category.blocks_wish());

    let valid_routine: TurnToneVerdict = serde_json::from_value(
        json!({"interaction_targets": [], "tone_category": "routine_neutral"}),
    )
    .unwrap();
    assert!(!valid_routine.tone_category.allows_reactive_comedy());
    assert!(valid_routine.tone_category.allows_facet_comedy());
    assert!(!valid_routine.tone_category.blocks_environment());
    assert!(!valid_routine.tone_category.blocks_wish());

    for invalid in [
        json!({"tone_category":"riffable"}),
        json!({"tone_category":"riffable","interaction_targets":null}),
        json!({"should_trigger": true, "interaction_targets": [], "tone_category": "riffable"}),
        json!({"interaction_targets": [], "tone_category": "unknown_tone"}),
        json!({"interaction_targets": [], "tone_category": "routine_neutral", "extra": 1}),
        json!({}),
    ] {
        assert!(
            serde_json::from_value::<TurnToneVerdict>(invalid).is_err(),
            "invalid TurnToneVerdict must fail"
        );
    }
}

#[test]
fn reconcile_with_clears_reactive_review_and_discards_unperformed_proposed_gag() {
    let mut state = CreativeState {
        pending_reactive_review: true,
        ..Default::default()
    };
    let review = FactReview {
        reactive_performed: Some(true),
        ..Default::default()
    };
    state
        .reconcile_with(&review, &[], "2026-01-01T00:00:00Z", 1, 5, 2, 8)
        .unwrap();
    assert!(!state.pending_reactive_review);

    state
        .reconcile_with(
            &FactReview::default(),
            &[],
            "2026-01-01T00:01:00Z",
            2,
            5,
            2,
            8,
        )
        .unwrap();

    state.running_gag = Some(RunningGag {
        id: "gag-1".into(),
        origin: RunningGagOrigin::FacetComedy,
        premise: "p".into(),
        actors: vec!["a".into()],
        current_beat: 0,
        prior_beats: vec![],
        pending_beat_review: true,
        pending_resolution: false,
        status: RunningGagStatus::Proposed,
        end_reason: None,
        source_turn: 3,
    });
    let review_fail = FactReview {
        running_gag: Some(RunningGagReview {
            id: "gag-1".into(),
            performed: false,
            beat_summary: None,
            closed_in_narrative: false,
            evidence: vec![],
        }),
        ..Default::default()
    };
    state
        .reconcile_with(&review_fail, &[], "2026-01-01T00:02:00Z", 3, 5, 2, 8)
        .unwrap();
    assert!(state.running_gag.is_none());
    assert!(state.ended_running_gags.is_empty());
}

#[test]
fn reconcile_with_advances_and_resolves_running_gag() {
    let mut state = CreativeState {
        running_gag: Some(RunningGag {
            id: "gag-2".into(),
            origin: RunningGagOrigin::ReactiveComedy,
            premise: "p".into(),
            actors: vec!["a".into()],
            current_beat: 0,
            prior_beats: vec![],
            pending_beat_review: true,
            pending_resolution: false,
            status: RunningGagStatus::Proposed,
            end_reason: None,
            source_turn: 3,
        }),
        ..Default::default()
    };
    let beat1 = FactReview {
        running_gag: Some(RunningGagReview {
            id: "gag-2".into(),
            performed: true,
            beat_summary: Some("beat 1".into()),
            closed_in_narrative: false,
            evidence: vec![Citation { turn: 4 }],
        }),
        ..Default::default()
    };
    state
        .reconcile_with(
            &beat1,
            &[(4, "she delivered quoted beat 1")],
            "2026-01-01T00:03:00Z",
            4,
            5,
            2,
            8,
        )
        .unwrap();
    let active = state.running_gag.as_ref().unwrap();
    assert_eq!(active.status, RunningGagStatus::Active);
    assert_eq!(active.current_beat, 1);
    assert!(!active.pending_beat_review);

    state.running_gag.as_mut().unwrap().pending_beat_review = true;
    let beat2_close = FactReview {
        running_gag: Some(RunningGagReview {
            id: "gag-2".into(),
            performed: true,
            beat_summary: Some("beat 2".into()),
            closed_in_narrative: true,
            evidence: vec![Citation { turn: 5 }],
        }),
        ..Default::default()
    };
    state
        .reconcile_with(
            &beat2_close,
            &[(5, "she delivered quoted beat 2")],
            "2026-01-01T00:04:00Z",
            5,
            5,
            2,
            8,
        )
        .unwrap();
    assert!(state.running_gag.is_none());
    assert_eq!(state.ended_running_gags.len(), 1);
    assert_eq!(
        state.ended_running_gags[0].status,
        RunningGagStatus::Resolved
    );
}

#[test]
fn reconcile_with_enforces_pending_beat_presence_and_gag_id_at_boundary() {
    let mut clean = CreativeState::default();
    for unexpected in [
        FactReview {
            reactive_performed: Some(false),
            ..Default::default()
        },
        FactReview {
            environment_performed: Some(false),
            ..Default::default()
        },
        FactReview {
            wish_performed: Some(false),
            ..Default::default()
        },
        FactReview {
            running_gag: Some(RunningGagReview {
                id: "gag-x".into(),
                performed: false,
                beat_summary: None,
                closed_in_narrative: false,
                evidence: vec![],
            }),
            ..Default::default()
        },
    ] {
        assert!(
            clean
                .reconcile_with(&unexpected, &[], "2026-01-01T00:00:00Z", 1, 5, 2, 8)
                .is_err()
        );
    }

    let mut pending_gag = CreativeState {
        running_gag: Some(RunningGag {
            id: "gag-expected".into(),
            origin: RunningGagOrigin::FacetComedy,
            premise: "p".into(),
            actors: vec!["a".into()],
            current_beat: 0,
            prior_beats: vec![],
            pending_beat_review: true,
            pending_resolution: false,
            status: RunningGagStatus::Proposed,
            end_reason: None,
            source_turn: 1,
        }),
        ..Default::default()
    };
    assert!(
        pending_gag
            .reconcile_with(&FactReview::default(), &[], "2026-01-01T00:01:00Z", 2, 5, 2, 8)
            .is_err()
    );
    let wrong_id = FactReview {
        running_gag: Some(RunningGagReview {
            id: "gag-wrong".into(),
            performed: false,
            beat_summary: None,
            closed_in_narrative: false,
            evidence: vec![],
        }),
        ..Default::default()
    };
    assert!(
        pending_gag
            .reconcile_with(&wrong_id, &[], "2026-01-01T00:01:00Z", 2, 5, 2, 8)
            .is_err()
    );
}

#[test]
fn accepted_setup_hooks_start_established_and_setup_schema_binds_target_turns() {
    let mut state = CreativeState::default();
    let proposals = HookProposals::new(vec![HookCandidate {
        detail: "香草约好晚上一起试做焦糖布丁".into(),
        evidence: Citation { turn: 12 },
        earliest_time: None,
    }])
    .check(&[12], [12], 5)
    .unwrap();
    state
        .accept_hooks(&proposals, 12, "seed", 13, "2026-09-04T06:28:00+09:00")
        .unwrap();
    assert_eq!(state.last_setup_turn, Some(12));
    assert_eq!(state.hooks.len(), 1);
    assert_eq!(state.hooks[0].status, HookStatus::Established);
    assert_eq!(state.hooks[0].evidence, vec![Citation { turn: 12 }]);
    assert_eq!(state.hooks[0].created_at, "2026-09-04T06:28:00+09:00");
    assert_eq!(state.active_hook_count(Some("2026-09-04T06:30:00+09:00")), 1);

    // Missing or null evidence is rejected at deserialization.
    assert!(
        serde_json::from_value::<HookProposals>(json!({"candidates":[{
            "detail": "无证据微线索",
            "evidence": null,
            "earliest_time": null
        }]}))
        .is_err()
    );
    assert!(
        serde_json::from_value::<HookProposals>(json!({"candidates":[{
            "detail": "旧字段名",
            "existing_evidence": {"turn": 12},
            "earliest_time": null
        }]}))
        .is_err()
    );

    // Setup schema stays turn-invariant for cache reuse; semantic sampling rejects older turns.
    let schema = crate::components::planning::EventsResult::schema(5).unwrap();
    assert!(
        schema["$defs"]["Citation"]["properties"]["turn"]
            .get("enum")
            .is_none()
    );
    assert_eq!(
        schema["$defs"]["Citation"]["properties"]["turn"]["minimum"],
        json!(1)
    );
    let bad = HookProposals::new(vec![HookCandidate {
        detail: "older turn detail".into(),
        evidence: Citation { turn: 12 },
        earliest_time: None,
    }]);
    assert!(bad.check(&[14], [12, 14], 5).is_err());
}

fn sample_wire_comedy_opening() -> ComedyOpening {
    ComedyOpening {
        mode: ComedyBeatMode::Closing,
        buildup: "巧克力把菜单看反了，盯着甜品页一路认真研究".into(),
        punch: "巧克力理直气壮要点一份热冰沙".into(),
        aftershock: Some("香草默默把菜单正过来提醒她别把冰块煮化".into()),
        actors: vec!["巧克力".into(), "香草".into()],
        selection_actors: vec![],
        unresolved: None,
        gag_premise: None,
    }
}

#[test]
fn selected_comedy_beat_reactive_wire_and_unknown_field_rejection() {
    use crate::components::planning::state::PlanningState;

    let opening = sample_wire_comedy_opening();
    let beat_wire = json!({
        "id": "reactive-turn-73",
        "kind": "reactive",
        "opening": opening,
    });
    let parsed_beat: SelectedComedyBeat = serde_json::from_value(beat_wire.clone()).unwrap();
    assert_eq!(parsed_beat.id, "reactive-turn-73");
    assert_eq!(parsed_beat.kind, StandaloneComedyKind::Reactive);
    assert!(parsed_beat.is_closing());
    assert_eq!(serde_json::to_value(&parsed_beat).unwrap(), beat_wire);

    // Unknown fields (including legacy comic_mechanism and setup/foil_or_ally/key_line) must fail.
    let mut with_unknown = beat_wire.clone();
    with_unknown["unexpected"] = json!(123);
    assert!(serde_json::from_value::<SelectedComedyBeat>(with_unknown).is_err());

    let mut with_legacy_mech = beat_wire.clone();
    with_legacy_mech["opening"]["comic_mechanism"] = json!("legacy");
    assert!(serde_json::from_value::<SelectedComedyBeat>(with_legacy_mech).is_err());

    let mut with_legacy_key_line = beat_wire.clone();
    with_legacy_key_line["opening"]["key_line"] = json!("legacy");
    assert!(serde_json::from_value::<SelectedComedyBeat>(with_legacy_key_line).is_err());

    let mut with_legacy_new_details = beat_wire.clone();
    with_legacy_new_details["opening"]["new_details"] = json!([]);
    assert!(serde_json::from_value::<SelectedComedyBeat>(with_legacy_new_details).is_err());

    // Closing mode must omit unresolved; volley mode must require non-blank unresolved.
    let mut closing_with_unresolved = beat_wire.clone();
    closing_with_unresolved["opening"]["unresolved"] = json!("不应存在");
    assert!(serde_json::from_value::<SelectedComedyBeat>(closing_with_unresolved).is_err());

    let mut volley_without_unresolved = beat_wire.clone();
    volley_without_unresolved["opening"]["mode"] = json!("volley");
    volley_without_unresolved["opening"]["unresolved"] = json!(null);
    assert!(serde_json::from_value::<SelectedComedyBeat>(volley_without_unresolved).is_err());

    let mut volley_blank_unresolved = beat_wire.clone();
    volley_blank_unresolved["opening"]["mode"] = json!("volley");
    volley_blank_unresolved["opening"]["unresolved"] = json!("   ");
    assert!(serde_json::from_value::<SelectedComedyBeat>(volley_blank_unresolved).is_err());

    // Legacy closing_beat field on current SelectedComedyBeat must fail deserialization.
    let mut with_legacy_closing = beat_wire.clone();
    with_legacy_closing["closing_beat"] = json!(true);
    assert!(serde_json::from_value::<SelectedComedyBeat>(with_legacy_closing).is_err());

    // Invalid reactive beat with gag_id must fail.
    let mut reactive_with_gag_id = beat_wire;
    reactive_with_gag_id["gag_id"] = json!("gag-1");
    assert!(serde_json::from_value::<SelectedComedyBeat>(reactive_with_gag_id).is_err());

    let mut ps = PlanningState::default();
    let drama = ps.drama.as_mut().unwrap();
    drama.creative.selected_comedy_beat = Some(parsed_beat);
    drama.creative.pending_reactive_review = true;
    drama.creative.running_gag = Some(RunningGag {
        id: "gag-reactive-turn-73".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "热冰沙点单乌龙".into(),
        actors: vec!["巧克力".into(), "香草".into()],
        current_beat: 0,
        prior_beats: vec![],
        pending_beat_review: true,
        pending_resolution: false,
        status: RunningGagStatus::Proposed,
        end_reason: None,
        source_turn: 73,
    });
    let raw = serde_json::to_string(&ps).unwrap();
    assert_eq!(PlanningState::decode(&raw).unwrap().as_state(), &ps);
}

#[test]
fn planning_state_comedy_escalation_running_gags_and_rejections_round_trip() {
    use crate::components::planning::proposals::{
        Proposal, ProposalContent, ProposalRejection, RejectionRecord, RejectionScope,
    };
    use crate::components::planning::state::PlanningState;

    let mut opening = sample_wire_comedy_opening();
    opening.mode = ComedyBeatMode::Volley;
    opening.unresolved = Some("香草怎么接话".into());
    let mut ps = PlanningState::default();
    let drama = ps.drama.as_mut().unwrap();
    drama.creative.selected_comedy_beat = Some(SelectedComedyBeat {
        id: "escalation-gag-1-turn-74".into(),
        kind: StandaloneComedyKind::Escalation {
            gag_id: "gag-1".into(),
        },
        opening: opening.clone(),
    });
    assert!(
        !drama
            .creative
            .selected_comedy_beat
            .as_ref()
            .unwrap()
            .is_closing()
    );
    drama.creative.running_gag = Some(RunningGag {
        id: "gag-1".into(),
        origin: RunningGagOrigin::FacetComedy,
        premise: "把小物当宝贝".into(),
        actors: vec!["巧克力".into(), "香草".into()],
        current_beat: 1,
        prior_beats: vec!["第一拍".into()],
        pending_beat_review: true,
        pending_resolution: false,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 70,
    });
    drama.creative.ended_running_gags = vec![
        RunningGag {
            id: "gag-resolved".into(),
            origin: RunningGagOrigin::ReactiveComedy,
            premise: "已收尾的梗".into(),
            actors: vec!["巧克力".into()],
            current_beat: 2,
            prior_beats: vec!["一".into(), "二".into()],
            pending_beat_review: false,
            pending_resolution: false,
            status: RunningGagStatus::Resolved,
            end_reason: Some("自然收尾".into()),
            source_turn: 60,
        },
        RunningGag {
            id: "gag-dropped".into(),
            origin: RunningGagOrigin::FacetComedy,
            premise: "被放弃的梗".into(),
            actors: vec!["香草".into()],
            current_beat: 1,
            prior_beats: vec!["一".into()],
            pending_beat_review: false,
            pending_resolution: false,
            status: RunningGagStatus::Dropped,
            end_reason: Some("气氛不合".into()),
            source_turn: 50,
        },
    ];
    drama.creative.proposal_rejections = vec![
        RejectionRecord {
            turn: 72,
            sources: vec!["audit".into()],
            rejection: ProposalRejection {
                proposal_ref: "reactive:reactive-turn-72".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "设定冲突".into(),
                basis: "原文未提及".into(),
            },
            original: Proposal {
                reference: "reactive:reactive-turn-72".into(),
                content: ProposalContent::ReactiveComedy {
                    beat_id: "reactive-turn-72".into(),
                    opening: opening.clone(),
                },
            },
        },
        RejectionRecord {
            turn: 73,
            sources: vec!["verify".into()],
            rejection: ProposalRejection {
                proposal_ref: "escalation:gag-1:turn-73".into(),
                scope: RejectionScope::FuturePlan {
                    impact: "后续不再沿用该道具".into(),
                },
                faulty_premise: "道具已损坏".into(),
                basis: "第72轮已损坏".into(),
            },
            original: Proposal {
                reference: "escalation:gag-1:turn-73".into(),
                content: ProposalContent::ComedyEscalation {
                    gag_id: "gag-1".into(),
                    opening,
                },
            },
        },
    ];
    let creative_raw = serde_json::to_string(&drama.creative).unwrap();
    let creative_decoded: CreativeState = serde_json::from_str(&creative_raw).unwrap();
    assert_eq!(creative_decoded, drama.creative);

    let raw = serde_json::to_string(&ps).unwrap();
    assert_eq!(PlanningState::decode(&raw).unwrap().as_state(), &ps);
}

#[test]
fn payoff_accepts_tea_care_initiator_without_a_facet_draw_and_checks_participants() {
    let foreground = vec!["红豆".into(), "嘉祥".into()];
    let mut opening = Opening {
        cue: "红豆拿起煎茶壶问嘉祥要不要续杯".into(),
        actors: foreground.clone(),
        selection_actors: vec!["红豆".into()],
    };
    assert!(opening.validate_payoff(&foreground));
    opening.selection_actors.push("红豆".into());
    assert!(!opening.validate_payoff(&foreground));
    opening.selection_actors = vec!["时雨".into()];
    assert!(!opening.validate_payoff(&foreground));
    opening.actors.push("时雨".into());
    assert!(!opening.validate_payoff(&foreground));
    opening.actors = foreground.clone();
    opening.selection_actors.clear();
    assert!(opening.validate_payoff(&foreground));
    opening.cue = "*拿起茶壶*问续杯".into();
    assert!(!opening.validate_payoff(&foreground));
    opening.cue.clear();
    assert!(!opening.validate_payoff(&foreground));
}

#[test]
fn reactive_comedy_and_escalation_require_instructions_when_enabled_and_bound_candidates() {
    let history = HistoryPolicy::compact(65_000, 8).unwrap();
    let mut reactive = ReactiveComedyConfig {
        enabled: true,
        probability: 0.5,
        candidate_count: 1,
        history,
        timeout_seconds: 60,
        instructions: "   ".into(),
    };
    assert!(reactive.validate().is_err());
    reactive.enabled = false;
    assert!(reactive.validate().is_ok());
    reactive.candidate_count = 21;
    assert!(reactive.validate().is_err());
    reactive.enabled = true;
    reactive.candidate_count = 20;
    reactive.instructions = "non-empty".into();
    assert!(reactive.validate().is_ok());

    let mut escalation = ComedyEscalationConfig {
        enabled: true,
        soft_beats: 3,
        hard_max_beats: 5,
        history,
        timeout_seconds: 60,
        instructions: " \t ".into(),
    };
    assert!(escalation.validate().is_err());
    escalation.enabled = false;
    assert!(escalation.validate().is_ok());
    escalation.enabled = true;
    escalation.instructions = "non-empty".into();
    assert!(escalation.validate().is_ok());
}
