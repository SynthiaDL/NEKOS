use super::*;
use serde_json::json;

#[test]
fn payoff_wire_requires_a_ready_hook_and_rejects_retired_openings() {
    let mut wire = serde_json::to_value(CreativeState::default()).unwrap();
    wire["selected_payoff"] = json!("hook");
    assert!(
        serde_json::from_value::<CreativeState>(wire.clone())
            .unwrap_err()
            .to_string()
            .contains("ready hook")
    );
    wire["hooks"] = json!([{"id":"hook","detail":"tea","earliest_time":null,"status":"ready","evidence":[{"turn":1}],"ready_since":1,"payoff_backoff_until_turn":null,"payoff_miss_count":0,"created_turn":1,"created_at":"2026-10-19T10:00:00Z"}]);
    let state: CreativeState = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(state.selected_payoff.as_ref().unwrap().hook_id, "hook");
    assert_eq!(serde_json::to_value(state).unwrap(), wire);
    let mut duplicate = wire.clone();
    let other = duplicate["hooks"][0].clone();
    duplicate["hooks"].as_array_mut().unwrap().push(other);
    assert!(serde_json::from_value::<CreativeState>(duplicate).is_err());
    let mut wrong = wire.clone();
    wrong["hooks"][0]["status"] = json!("established");
    assert!(serde_json::from_value::<CreativeState>(wrong).is_err());
    wire["payoff_opening"] = json!({"cue":"begin","actors":["a"],"selection_actors":["a"]});
    assert!(serde_json::from_value::<CreativeState>(wire).is_err());
}

#[test]
fn turn_assessment_wire_is_flat_closed_and_requires_complete_evaluations() {
    let schema = schemars::schema_for!(TurnAssessmentVerdict).to_value();
    let wire = json!({
        "tone_category": "routine_neutral",
        "interaction_targets": ["a"],
        "trigger_kind": "mid_scene",
        "evaluations": [{"id": "one", "verdict": "expired"}]
    });
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["properties"].as_object().unwrap().len(), 4);
    assert_eq!(schema["required"].as_array().unwrap().len(), 4);
    let verdict: TurnAssessmentVerdict = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(verdict).unwrap(), wire);
    for key in wire.as_object().unwrap().keys() {
        assert!(
            schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s == key)
        );
        let mut missing = wire.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert!(serde_json::from_value::<TurnAssessmentVerdict>(missing).is_err());
    }
    for (key, value) in [
        ("trigger_kind", json!("unknown")),
        ("should_trigger", json!(false)),
        ("evaluations", json!([{"id": " ", "verdict": "act_now"}])),
        (
            "evaluations",
            json!([{"id":"one","verdict":"expired"},{"id":"one","verdict":"mention_ahead"}]),
        ),
    ] {
        let mut bad = wire.clone();
        bad[key] = value;
        assert!(serde_json::from_value::<TurnAssessmentVerdict>(bad).is_err());
    }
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
        json!({"interaction_targets": [], "tone_category": "light_banter"}),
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
fn unadopted_permission_expires_and_unperformed_legacy_proposal_is_discarded() {
    let mut state = CreativeState {
        comedy_permission: Some(ComedyPermission::Reactive {
            interaction_targets: vec!["a".into()],
        }),
        ..Default::default()
    };
    state
        .reconcile(&FactReview::default(), &[], "2026-01-01T00:00:00Z", 1)
        .unwrap();
    assert!(state.comedy_permission.is_none());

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
            environment_review: Some(EnvironmentReview {
                turn: 1,
                condition: None,
            }),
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
fn selected_comedy_beat_escalation_wire_and_unknown_field_rejection() {
    use crate::components::planning::state::PlanningState;

    let opening = sample_wire_comedy_opening();
    let beat_wire = json!({
        "id": "escalation-turn-73",
        "kind": "escalation",
        "gag_id":"gag-1",
        "opening": opening,
    });
    let parsed_beat: SelectedComedyBeat = serde_json::from_value(beat_wire.clone()).unwrap();
    assert_eq!(parsed_beat.id, "escalation-turn-73");
    assert_eq!(parsed_beat.gag_id, "gag-1");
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
    reactive_with_gag_id["kind"] = json!("reactive");
    assert!(serde_json::from_value::<SelectedComedyBeat>(reactive_with_gag_id).is_err());

    let mut ps = PlanningState::default();
    let drama = ps.drama.as_mut().unwrap();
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
        kind: EscalationKind::Escalation,
        gag_id: "gag-1".into(),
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
fn comedy_probabilities_and_writer_contracts_are_checked_independently() {
    let mut facet = FacetComedyConfig {
        enabled: true,
        probability: 0.25,
        writer_contracts: None,
    };
    assert!(facet.validate().is_err());
    facet.enabled = false;
    assert!(facet.validate().is_ok());
    facet.enabled = true;
    facet.writer_contracts = Some(FacetComedyWriterContracts {
        single_beat: "single".into(),
        multi_beat: "multi".into(),
    });
    assert!(facet.validate().is_ok());
    facet.writer_contracts = Some(FacetComedyWriterContracts {
        single_beat: " ".into(),
        multi_beat: "multi".into(),
    });
    assert!(facet.validate().is_err());

    let mut reactive = ReactiveComedyConfig {
        enabled: true,
        probability: 0.5,
        writer_contract: None,
    };
    assert!(reactive.validate().is_err());
    reactive.writer_contract = Some("reactive".into());
    assert!(reactive.validate().is_ok());
    reactive.enabled = false;
    reactive.writer_contract = None;
    assert!(reactive.validate().is_ok());
    reactive.probability = 1.1;
    assert!(reactive.validate().is_err());
    let mut escalation = ComedyEscalationConfig {
        enabled: true,
        soft_beats: 3,
        hard_max_beats: 5,
        writer_contracts: None,
    };
    assert!(escalation.validate().is_err());
    escalation.enabled = false;
    assert!(escalation.validate().is_ok());
    escalation.enabled = true;
    escalation.writer_contracts = Some(ComedyWriterContracts {
        advance: "advance".into(),
        soft_limit: "soft".into(),
        closing_only: "close".into(),
    });
    assert!(escalation.validate().is_ok());
}

#[test]
fn new_gag_needs_a_free_slot_and_never_reopens_an_ended_beat() {
    let first = FactReview {
        new_gag: Some(Box::new(NewGag {
            actors: vec!["a".into()],
            premise: "premise".into(),
            beat_summary: "beat one".into(),
            evidence: Citation { turn: 1 },
        })),
        ..Default::default()
    };
    let at = "2026-01-01T00:00:00Z";
    let mut state = CreativeState {
        comedy_permission: Some(ComedyPermission::Facet {
            actors: vec!["a".into()],
            single_beat: true,
        }),
        ..Default::default()
    };
    assert!(state.reconcile(&first, &[(1, at)], at, 2).is_err());
    state.comedy_permission = None;
    state.gag_discovery_blocked = true;
    assert!(state.reconcile(&first, &[(1, at)], at, 2).is_err());
    state.reconcile(&FactReview::default(), &[], at, 1).unwrap();
    assert!(state.can_discover_gag());
    state.reconcile(&first, &[(1, at)], at, 2).unwrap();
    let gag = state.running_gag.as_mut().unwrap();
    gag.pending_beat_review = true;
    gag.pending_resolution = true;
    let mut invalid = FactReview {
        running_gag: Some(RunningGagReview {
            id: gag.id.clone(),
            performed: true,
            closed_in_narrative: true,
            beat_summary: Some("last beat".into()),
            evidence: vec![Citation { turn: 2 }],
        }),
        ..first
    };
    invalid.new_gag.as_mut().unwrap().evidence.turn = 2;
    let original = state.clone();
    assert!(
        state
            .reconcile(&invalid, &[(1, at), (2, at)], at, 3)
            .is_err()
    );
    assert_eq!(state, original);
    invalid.new_gag = None;
    state
        .reconcile(&invalid, &[(1, at), (2, at)], at, 3)
        .unwrap();
    assert!(state.running_gag.is_none());
    assert_eq!(state.ended_running_gags.len(), 1);
    assert_eq!(state.ended_running_gags[0].current_beat, 2);
}
