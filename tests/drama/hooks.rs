use super::support::{catalog, citation, eligible};
use nekos::components::planning::drama::DramaState;
use nekos::components::planning::drama::InterventionAssessment;
use nekos::components::planning::drama::events::Citation;
use nekos::components::planning::drama::events::CreativeState;
use nekos::components::planning::drama::events::FactReview;
use nekos::components::planning::drama::events::Hook;
use nekos::components::planning::drama::events::HookCandidate;
use nekos::components::planning::drama::events::HookProposals;
use nekos::components::planning::drama::events::HookReview;
use nekos::components::planning::drama::events::HookStatus;

const AT: &str = "2026-10-04T10:00:00Z";

fn hook_candidate(evidence: Citation) -> HookCandidate {
    HookCandidate {
        detail: "shell".into(),
        evidence,
        earliest_time: Some("2026-10-05T10:00:00Z".into()),
    }
}

fn hook_candidates(evidence: Citation) -> HookProposals {
    HookProposals::new(vec![hook_candidate(evidence)])
}

#[test]
fn setup_generation_records_last_setup_turn_and_establishes_committed_hooks() {
    let mut s = CreativeState::default();
    let checked = hook_candidates(citation(1)).check(&[1], [1], 5).unwrap();
    s.accept_hooks(&checked, 1, "seed", 2, AT).unwrap();
    assert_eq!(s.hooks[0].status, HookStatus::Established);
    assert_eq!(s.hooks[0].evidence, vec![citation(1)]);
    assert_eq!(s.hooks[0].created_at, AT);
    assert_eq!(s.last_setup_turn, Some(1));
    assert!(s.ready_hook(2).is_none());
    assert!(s.accept_hooks(&checked, 1, "seed", 2, AT).is_err());
}

#[test]
fn hook_can_be_invalidated_by_committed_change_and_rejects_blank_detail() {
    let mut state = CreativeState::default();
    let committed = vec![(1, "ball shell"), (2, "finished playing and went home")];
    let committed_turns = committed.iter().map(|(turn, _)| *turn);
    let mut blank_candidate = hook_candidate(citation(1));
    blank_candidate.detail = "   ".into();
    let blank = HookProposals::new(vec![blank_candidate])
        .check(&[1], committed_turns.clone(), 5)
        .unwrap();
    let mut blank_state = state.clone();
    blank_state.accept_hooks(&blank, 1, "seed", 2, AT).unwrap();
    assert!(blank_state.hooks.is_empty());
    assert_eq!(blank_state.last_setup_turn, Some(1));

    let proposals = hook_candidates(citation(1))
        .check(&[1], committed_turns, 5)
        .unwrap();
    state.accept_hooks(&proposals, 1, "seed", 2, AT).unwrap();
    assert_eq!(state.hooks.len(), 1);
    let review = FactReview {
        hooks: vec![HookReview {
            id: state.hooks[0].id.clone(),
            status: HookStatus::Invalidated,
            evidence: vec![citation(2)],
        }],
        ..Default::default()
    };
    state
        .reconcile(&review, &committed, "2026-10-04T10:00:00Z", 3)
        .unwrap();
    assert_eq!(state.hooks[0].status, HookStatus::Invalidated);
    assert!(state.ready_hook(3).is_none());
}

#[test]
fn invalidation_requires_committed_evidence_and_failure_preserves_hook() {
    let mut state = CreativeState::default();
    let committed = [(1, "ball shell"), (2, "opportunity ended")];
    let checked = hook_candidates(citation(1))
        .check(&[1], committed.iter().map(|(turn, _)| *turn), 5)
        .unwrap();
    state.accept_hooks(&checked, 1, "seed", 2, AT).unwrap();
    let before = state.clone();
    let mut review = FactReview {
        hooks: vec![HookReview {
            id: state.hooks[0].id.clone(),
            status: HookStatus::Invalidated,
            evidence: vec![],
        }],
        ..Default::default()
    };
    assert!(
        state
            .reconcile(&review, &committed, "2026-10-05T10:00:00Z", 3)
            .is_err()
    );
    assert_eq!(state, before);
    review.hooks[0].evidence = vec![citation(99)];
    assert!(
        state
            .reconcile(&review, &committed, "2026-10-05T10:00:00Z", 3)
            .is_err()
    );
    assert_eq!(state, before);
    review.hooks[0].evidence = vec![citation(2)];
    state
        .reconcile(&review, &committed, "2026-10-05T10:00:00Z", 3)
        .unwrap();
    assert_eq!(state.hooks[0].status, HookStatus::Invalidated);
}

#[test]
fn payoff_requires_established_evidence_time_and_new_final_unfolding() {
    let mut s = CreativeState::default();
    let committed = vec![(1, "ball shell"), (2, "made a necklace")];
    let checked = hook_candidates(citation(1))
        .check(&[1], committed.iter().map(|(turn, _)| *turn), 5)
        .unwrap();
    s.accept_hooks(&checked, 1, "seed", 2, AT).unwrap();
    let id = s.hooks[0].id.clone();
    let ready = FactReview {
        candidates: vec![],
        amendments: vec![],
        hooks: vec![HookReview {
            id: id.clone(),
            status: HookStatus::Ready,
            evidence: vec![citation(1)],
        }],
        running_gag: None,
        new_gag: None,
        environment_review: None,
        wish_performed: None,
    };
    assert!(
        s.reconcile(&ready, &committed, "2026-10-04T10:00:00Z", 3)
            .is_err()
    );
    s.reconcile(&ready, &committed, "2026-10-05T10:00:00Z", 3)
        .unwrap();
    assert_eq!(s.ready_hook(3).unwrap().id, id);
    let mut recovered = ready;
    recovered.hooks[0].status = HookStatus::Recovered;
    s.selected_payoff =
        Some(nekos::components::planning::drama::events::SelectedPayoff { hook_id: id });
    assert!(
        s.reconcile(&recovered, &committed, "2026-10-05T10:00:00Z", 3)
            .is_err()
    );
    recovered.hooks[0].evidence.push(citation(2));
    s.reconcile(&recovered, &committed, "2026-10-05T10:00:00Z", 3)
        .unwrap();
    assert_eq!(s.hooks[0].status, HookStatus::Recovered);
}

#[test]
fn ready_payoff_and_ordinary_cooldown_are_independent() {
    let mut c = catalog();
    *c.turn_pressure_mut() = 12.0;
    let characters: Vec<_> = c
        .facets()
        .iter()
        .flat_map(|f| f.characters.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let assessment = InterventionAssessment {
        reviews: vec![],
        facts: FactReview::default(),
        activity_turns: vec![],
        pending_requests: vec![],
        eligibility: characters.iter().map(|a| eligible(a, true)).collect(),
    };
    let mut state = DramaState::default();
    state.cooldown_remaining = 2;
    state.pressure = 3.0;
    state.creative.hooks.push(Hook {
        id: "ready".into(),
        detail: "shell".into(),
        earliest_time: Some("2026-10-05T10:00:00Z".into()),
        status: HookStatus::Ready,
        evidence: vec![citation(1)],
        ready_since: Some(2),
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 1,
        created_at: AT.into(),
    });
    {
        crate::planning_test_support::advance(
            &state,
            &assessment,
            crate::planning_test_support::Boundary {
                config: &(c).clone().check(&characters).unwrap(),
                player: "嘉祥",
                seed_material: "seed",
                turn: 2,
                at: "2026-10-05T10:00:00Z",
                minutes: 5.0,
            },
        )
        .map(|next| state = next)
    }
    .unwrap();
    assert!(state.directions.is_empty());
    assert_eq!(state.last_trace.as_ref().unwrap()["skip"], "cooldown");
    assert_eq!(state.creative.ready_hook(3).unwrap().id, "ready");
}

#[test]
fn hook_deltas_preserve_establishment_and_recovery_still_needs_new_proof() {
    let mut state = CreativeState::default();
    let committed = vec![(1, "ball shell"), (2, "made a necklace")];
    let checked = hook_candidates(citation(1))
        .check(&[1], committed.iter().map(|(turn, _)| *turn), 5)
        .unwrap();
    state.accept_hooks(&checked, 1, "seed", 2, AT).unwrap();
    let id = state.hooks[0].id.clone();
    state
        .reconcile(&FactReview::default(), &committed, "2026-10-05T10:00:00Z", 3)
        .unwrap();
    let mut review = FactReview {
        hooks: vec![HookReview {
            id,
            status: HookStatus::Ready,
            evidence: vec![],
        }],
        ..FactReview::default()
    };
    state
        .reconcile(&review, &committed, "2026-10-05T10:00:00Z", 3)
        .unwrap();
    assert_eq!(state.hooks[0].evidence, vec![citation(1)]);
    review.hooks[0].status = HookStatus::Recovered;
    let before = state.clone();
    assert!(
        state
            .reconcile(&review, &committed, "2026-10-05T10:00:00Z", 3)
            .is_err()
    );
    assert_eq!(state, before);
    review.hooks[0].evidence = vec![citation(2)];
    state
        .reconcile(&review, &committed, "2026-10-05T10:00:00Z", 3)
        .unwrap();
    assert_eq!(state.hooks[0].evidence.len(), 2);
}

#[test]
fn setup_target_turn_bound_and_pool_capacity_are_enforced_without_mutation() {
    let mut state = CreativeState::default();
    let committed = [(1, "old turn"), (2, "latest turn")];
    let committed_turns = committed.iter().map(|(turn, _)| *turn);
    let before = state.clone();
    let out_of_scope = hook_candidates(citation(1));
    let message = out_of_scope
        .check(&[2], committed_turns.clone(), 5)
        .unwrap_err()
        .to_string();
    assert!(message.contains("target_turns"), "{message}");
    assert_eq!(state, before);

    let make_cfg = |max_active_hooks, max_scheduled_hooks| {
        nekos::components::planning::drama::events::SetupsConfig {
            candidate_count: 5,
            max_active_hooks,
            max_scheduled_hooks,
        }
    };
    let empty = HookProposals::new(vec![])
        .check(&[2], committed_turns.clone(), 5)
        .unwrap();
    state.accept_hooks(&empty, 2, "seed", 3, AT).unwrap();
    assert!(state.hooks.is_empty());
    assert_eq!(state.last_setup_turn, Some(2));
    assert!(state.setup_capacity(&make_cfg(1, 1), AT).scheduled);

    // This established hook has earliest_time = 2026-10-05T10:00:00Z (> AT = 2026-10-04T10:00:00Z),
    // so at AT it is clock-dormant (counted against max_scheduled_hooks, not max_active_hooks).
    let checked = hook_candidates(citation(2))
        .check(&[2], committed_turns, 5)
        .unwrap();
    state.accept_hooks(&checked, 2, "seed", 3, AT).unwrap();
    assert!(state.hooks[0].is_time_dormant(AT));
    assert_eq!(state.active_hook_count(Some(AT)), 0);
    assert_eq!(state.scheduled_hook_count(Some(AT)), 1);
    assert!(state.setup_capacity(&make_cfg(1, 2), AT).scheduled);
    assert!(!state.setup_capacity(&make_cfg(1, 1), AT).scheduled);

    // Once committed time reaches earliest_time, it wakes into the active pool automatically.
    let woken_at = "2026-10-05T10:00:00Z";
    assert!(!state.hooks[0].is_time_dormant(woken_at));
    assert_eq!(state.active_hook_count(Some(woken_at)), 1);
    assert_eq!(state.scheduled_hook_count(Some(woken_at)), 0);
    assert!(!state.setup_capacity(&make_cfg(1, 2), woken_at).active);
    assert!(state.setup_capacity(&make_cfg(2, 2), woken_at).active);
}

#[test]
fn setup_schema_is_turn_invariant_and_sample_rejects_backward_mining() {
    let mut schema = nekos::components::planning::EventsResult::schema(1).unwrap();
    // Extract the candidate list from the actual combined Events wire schema.
    schema["properties"] = serde_json::json!({"candidates":schema["$defs"]["FactReview"]["properties"]["candidates"].clone()});
    schema["required"] = serde_json::json!(["candidates"]);
    assert!(
        schema["$defs"]["Citation"]["properties"]["turn"]
            .get("enum")
            .is_none()
    );
    let valid_existing = serde_json::json!({"candidates":[{
        "detail": "shell",
        "evidence": {"turn": 3},
        "earliest_time": null
    }]});
    assert!(jsonschema::validate(&schema, &valid_existing).is_ok());

    let null_evidence = serde_json::json!({"candidates":[{
        "detail": "new shell",
        "evidence": null,
        "earliest_time": null
    }]});
    assert!(jsonschema::validate(&schema, &null_evidence).is_err());

    let zero_turn = serde_json::json!({"candidates":[{
        "detail": "zero turn",
        "evidence": {"turn": 0},
        "earliest_time": null
    }]});
    assert!(jsonschema::validate(&schema, &zero_turn).is_err());

    let unexpected_trigger_window = serde_json::json!({"candidates":[{
        "detail": "legacy field",
        "evidence": {"turn": 3},
        "trigger_window": "obsolete",
        "earliest_time": null
    }]});
    assert!(jsonschema::validate(&schema, &unexpected_trigger_window).is_err());

    let backward_mining: HookProposals = serde_json::from_value(serde_json::json!({"candidates":[{
        "detail": "old shell",
        "evidence": {"turn": 2},
        "earliest_time": null
    }]}))
    .unwrap();
    assert!(backward_mining.check(&[3], [2, 3], 1).is_err());

    let candidate = serde_json::to_value(hook_candidate(citation(3))).unwrap();
    let excessive = serde_json::json!({"candidates": [candidate, candidate]});
    assert!(jsonschema::validate(&schema, &excessive).is_err());

    assert!(jsonschema::validate(&schema, &serde_json::json!({"candidates":[]})).is_ok());
}

#[test]
fn setup_candidate_limit_error_preserves_state() {
    let state = CreativeState::default();
    let before = state.clone();
    let candidate = hook_candidate(citation(1));
    let proposals = HookProposals::new(vec![candidate.clone(), candidate]);
    let message = proposals
        .check(&[1], [1], 1)
        .unwrap_err()
        .to_string();
    assert!(message.contains("candidate limit exceeded"));
    assert!(message.contains("maximum=1"));
    assert_eq!(state, before);
}

#[test]
fn declined_invitation_is_settled_from_committed_outcome_without_a_refusal_timer() {
    use nekos::components::planning::drama::events::{HookAmendment, SelectedPayoff};

    let mut state = CreativeState::default();
    let original = "草莓邀请嘉祥今晚去院子里看星星";
    let id = "invitation";
    state.hooks.push(Hook {
        id: id.into(),
        detail: original.into(),
        earliest_time: None,
        status: HookStatus::Ready,
        evidence: vec![citation(1)],
        ready_since: Some(2),
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 1,
        created_at: AT.into(),
    });
    state.selected_payoff = Some(SelectedPayoff { hook_id: id.into() });

    let mut cancelled = state.clone();
    let end = FactReview {
        hooks: vec![HookReview {
            id: id.into(),
            status: HookStatus::Invalidated,
            evidence: vec![citation(2)],
        }],
        ..Default::default()
    };
    cancelled
        .reconcile(
            &end,
            &[(1, original), (2, "嘉祥：今晚不去了。草莓：那就算了。")],
            AT,
            3,
        )
        .unwrap();
    assert_eq!(cancelled.hooks[0].status, HookStatus::Invalidated);
    assert_eq!(cancelled.hooks[0].payoff_miss_count, 0);
    assert!(cancelled.hooks[0].payoff_backoff_until_turn.is_none());

    let pending = "草莓改邀嘉祥明晚看星星，待答复";
    let change = FactReview {
        amendments: vec![HookAmendment {
            id: id.into(),
            replacement: HookCandidate {
                detail: pending.into(),
                earliest_time: None,
                evidence: citation(2),
            },
        }],
        ..Default::default()
    };
    let committed = [(1, original), (2, "嘉祥：今晚不去了。草莓：那明晚行不行？")];
    let before = state.clone();
    assert!(state.reconcile(&change, &committed[..1], AT, 2).is_err());
    assert_eq!(state, before);
    state.reconcile(&change, &committed, AT, 3).unwrap();
    assert_eq!(state.hooks.len(), 1);
    let amended = &state.hooks[0];
    assert_eq!(amended.id, id);
    assert_eq!(amended.detail, pending);
    assert_eq!(amended.evidence, vec![citation(1), citation(2)]);
    assert_eq!(amended.status, HookStatus::Established);
    assert!(amended.ready_since.is_none());
    assert_eq!(amended.payoff_miss_count, 0);
    assert!(amended.payoff_backoff_until_turn.is_none());
    assert!(state.selected_payoff.is_none());
    assert!(state.ready_hook(3).is_none());
}

#[test]
fn stepped_payoff_backoff_rotates_resets_on_new_evidence_and_never_auto_expires() {
    let schedule = &[3, 6, 12];
    let mut state = CreativeState::default();
    for (id, ready_since) in [("h1", 1), ("h2", 2)] {
        state.hooks.push(Hook {
            id: id.into(),
            detail: "shell".into(),
            earliest_time: Some("2026-10-05T10:00:00Z".into()),
            status: HookStatus::Ready,
            evidence: vec![citation(1)],
            ready_since: Some(ready_since),
            payoff_miss_count: 0,
            payoff_backoff_until_turn: None,
            created_turn: 1,
            created_at: AT.into(),
        });
    }
    assert_eq!(state.ready_hook(3).unwrap().id, "h1");
    state.record_payoff_bounce("h1", 3, schedule);
    assert_eq!(state.hooks[0].payoff_miss_count, 1);
    assert_eq!(state.hooks[0].payoff_backoff_until_turn, Some(6));
    // Backoff rotates to h2 (0 misses) even before turn 6, and h2 stays ahead of h1 at turn 6!
    assert_eq!(state.ready_hook(4).unwrap().id, "h2");
    assert_eq!(state.ready_hook(6).unwrap().id, "h2");

    // Bounce h2 once -> both backed off on turn 5; at turn 6 h1 is eligible while h2 waits until 7.
    state.record_payoff_bounce("h2", 4, schedule);
    assert!(state.ready_hook(5).is_none());
    assert_eq!(state.ready_hook(6).unwrap().id, "h1");

    // Repeated bounces on h1 step 3 -> 6 -> 12 -> 12 without auto-invalidating the Chekhov's gun.
    state.record_payoff_bounce("h1", 6, schedule);
    assert_eq!(state.hooks[0].payoff_miss_count, 2);
    assert_eq!(state.hooks[0].payoff_backoff_until_turn, Some(12));
    state.record_payoff_bounce("h1", 12, schedule);
    assert_eq!(state.hooks[0].payoff_miss_count, 3);
    assert_eq!(state.hooks[0].payoff_backoff_until_turn, Some(24));
    state.record_payoff_bounce("h1", 24, schedule);
    assert_eq!(state.hooks[0].payoff_miss_count, 4);
    assert_eq!(state.hooks[0].payoff_backoff_until_turn, Some(36));
    assert_eq!(state.hooks[0].status, HookStatus::Ready);

    // Organic new committed evidence on a non-payoff turn resets miss count and backoff immediately.
    let committed = vec![(1, "shell"), (25, "mentioned shell again")];
    state
        .reconcile(
            &FactReview {
                hooks: vec![HookReview {
                    id: "h1".into(),
                    status: HookStatus::Ready,
                    evidence: vec![citation(25)],
                }],
                ..Default::default()
            },
            &committed,
            "2026-10-05T10:00:00Z",
            26,
        )
        .unwrap();
    assert_eq!(state.hooks[0].payoff_miss_count, 0);
    assert_eq!(state.hooks[0].payoff_backoff_until_turn, None);
    assert_eq!(state.ready_hook(26).unwrap().id, "h1");

    // Writer unperformed bounce: selected_payoff left open at T+1 reconcile steps backoff automatically.
    state.selected_payoff = Some(nekos::components::planning::drama::events::SelectedPayoff {
        hook_id: "h1".into(),
    });
    state
        .reconcile(
            &FactReview::default(),
            &committed,
            "2026-10-05T10:05:00Z",
            27,
        )
        .unwrap();
    assert!(state.selected_payoff.is_none());
    assert_eq!(state.hooks[0].status, HookStatus::Ready);
    assert_eq!(state.hooks[0].payoff_miss_count, 1);
    assert_eq!(state.hooks[0].payoff_backoff_until_turn, Some(30));
}

#[test]
fn scene_exit_and_reentry_do_not_clear_payoff_backoff() {
    let schedule = &[3, 6, 12];
    let mut state = CreativeState::default();
    state.hooks.push(Hook {
        id: "h1".into(),
        detail: "改天店闲做栗子饭".into(),
        earliest_time: None,
        status: HookStatus::Ready,
        evidence: vec![citation(1)],
        ready_since: Some(2),
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 1,
        created_at: AT.into(),
    });
    state.record_payoff_bounce("h1", 3, schedule);
    state.record_payoff_bounce("h1", 6, schedule);
    state.record_payoff_bounce("h1", 12, schedule);
    assert_eq!(state.hooks[0].payoff_miss_count, 3);
    assert_eq!(state.hooks[0].payoff_backoff_until_turn, Some(24));

    let committed = vec![(1, "plan"), (14, "left hall"), (16, "returned to hall")];
    // Demoting Ready -> Established (even if the model attaches a scene-exit citation) preserves backoff.
    state
        .reconcile(
            &FactReview {
                hooks: vec![HookReview {
                    id: "h1".into(),
                    status: HookStatus::Established,
                    evidence: vec![citation(14)],
                }],
                ..Default::default()
            },
            &committed,
            AT,
            15,
        )
        .unwrap();
    assert_eq!(state.hooks[0].status, HookStatus::Established);
    assert_eq!(state.hooks[0].ready_since, None);
    assert_eq!(state.hooks[0].payoff_miss_count, 3);
    assert_eq!(state.hooks[0].payoff_backoff_until_turn, Some(24));

    // Re-entering Ready from Established (even with a scene-entry citation) also preserves backoff.
    state
        .reconcile(
            &FactReview {
                hooks: vec![HookReview {
                    id: "h1".into(),
                    status: HookStatus::Ready,
                    evidence: vec![citation(16)],
                }],
                ..Default::default()
            },
            &committed,
            AT,
            17,
        )
        .unwrap();
    assert_eq!(state.hooks[0].status, HookStatus::Ready);
    assert_eq!(state.hooks[0].payoff_miss_count, 3);
    assert_eq!(state.hooks[0].payoff_backoff_until_turn, Some(24));
    assert!(state.ready_hook(17).is_none());
    assert_eq!(state.ready_hook(24).unwrap().id, "h1");
}

#[test]
fn comedy_and_payoff_schedule_independently_of_ordinary_pressure() {
    use nekos::components::planning::drama::events::{
        EnvironmentTriggerKind, RunningGag, RunningGagOrigin, RunningGagStatus, TurnToneCategory,
    };

    let mut c = catalog();
    *c.turn_pressure_mut() = 2.0;
    let characters: Vec<_> = c
        .facets()
        .iter()
        .flat_map(|f| f.characters.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let checked = c.check(&characters).unwrap();
    let assessment = InterventionAssessment {
        reviews: vec![],
        facts: FactReview::default(),
        activity_turns: vec![],
        pending_requests: vec![],
        eligibility: characters.iter().map(|a| eligible(a, true)).collect(),
    };

    let make_ready_hook = || Hook {
        id: "ready-hook".into(),
        detail: "shell".into(),
        earliest_time: Some("2026-10-05T10:00:00Z".into()),
        status: HookStatus::Ready,
        evidence: vec![citation(1)],
        ready_since: Some(1),
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 1,
        created_at: AT.into(),
    };

    // 1. ComedyEscalation > Payoff (does not drop active running_gag).
    let mut s_esc = DramaState::default();
    s_esc.creative.hooks.push(make_ready_hook());
    s_esc.creative.running_gag = Some(RunningGag {
        id: "gag-1".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "mixup".into(),
        actors: vec![characters[0].clone()],
        current_beat: 1,
        prior_beats: vec!["beat 1".into()],
        pending_beat_review: false,
        pending_resolution: false,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 1,
    });
    let after_esc = crate::planning_test_support::advance(
        &s_esc,
        &assessment,
        crate::planning_test_support::Boundary {
            config: &checked,
            player: "嘉祥",
            seed_material: "esc-seed",
            turn: 2,
            at: "2026-10-05T10:00:00Z",
            minutes: 0.0,
        },
    )
    .unwrap();
    assert_eq!(
        after_esc.creative.running_gag.as_ref().map(|g| g.status),
        Some(RunningGagStatus::Active)
    );
    assert!(after_esc.creative.ended_running_gags.is_empty());

    // 2. Reactive comedy can run alongside an ordinary draw.
    let mut s_react = DramaState::default();
    s_react.pressure = 10.0;
    s_react.creative.hooks.push(make_ready_hook());
    let gate = crate::planning_test_support::turn_assessment(
        TurnToneCategory::Riffable,
        EnvironmentTriggerKind::None,
        vec![],
    );
    let after_react = crate::planning_test_support::advance_with_assessment(
        &s_react,
        &assessment,
        crate::planning_test_support::Boundary {
            config: &checked,
            player: "嘉祥",
            seed_material: "react-seed",
            turn: 2,
            at: "2026-10-05T10:00:00Z",
            minutes: 0.0,
        },
        Some(gate),
    )
    .unwrap();
    assert!(
        after_react.last_trace.as_ref().unwrap()["reactive_comedy"]["triggered"]
            .as_bool()
            .unwrap()
    );
    assert!(!after_react.directions.is_empty());

    let mut s_low = DramaState::default();
    s_low.pressure = 1.0;
    s_low.creative.hooks.push(make_ready_hook());
    let after_low = crate::planning_test_support::advance(
        &s_low,
        &assessment,
        crate::planning_test_support::Boundary {
            config: &checked,
            player: "嘉祥",
            seed_material: "low-seed",
            turn: 2,
            at: "2026-10-05T10:00:00Z",
            minutes: 0.0,
        },
    )
    .unwrap();
    assert!(
        (after_low.last_trace.as_ref().unwrap()["increment"]
            .as_f64()
            .unwrap()
            - 2.0)
            .abs()
            < 1e-9
    );
    assert_eq!(after_low.last_trace.as_ref().unwrap()["plot"], "payoff");

    let mut s_high = DramaState::default();
    s_high.pressure = 12.0;
    s_high.creative.hooks.push(make_ready_hook());
    let after_high = crate::planning_test_support::advance(
        &s_high,
        &assessment,
        crate::planning_test_support::Boundary {
            config: &checked,
            player: "嘉祥",
            seed_material: "high-seed",
            turn: 2,
            at: "2026-10-05T10:00:00Z",
            minutes: 0.0,
        },
    )
    .unwrap();
    assert!(!after_high.directions.is_empty());
    assert_eq!(after_high.last_trace.as_ref().unwrap()["plot"], "payoff");
    assert!(after_high.last_trace.as_ref().unwrap()["skip"].is_null());

    // 5. Solo player foreground (no non-player NPC): Payoff must be skipped instead of firing a doomed call.
    let solo_assessment = InterventionAssessment {
        reviews: vec![],
        facts: FactReview::default(),
        activity_turns: vec![],
        pending_requests: vec![],
        eligibility: characters.iter().map(|a| eligible(a, false)).collect(),
    };
    let mut s_solo = DramaState::default();
    s_solo.pressure = 1.0;
    s_solo.creative.hooks.push(make_ready_hook());
    let after_solo = crate::planning_test_support::advance(
        &s_solo,
        &solo_assessment,
        crate::planning_test_support::Boundary {
            config: &checked,
            player: "嘉祥",
            seed_material: "solo-seed",
            turn: 2,
            at: "2026-10-05T10:00:00Z",
            minutes: 0.0,
        },
    )
    .unwrap();
    assert_ne!(after_solo.last_trace.as_ref().unwrap()["plot"], "payoff");
    assert_eq!(after_solo.creative.hooks[0].payoff_backoff_until_turn, None);
}
