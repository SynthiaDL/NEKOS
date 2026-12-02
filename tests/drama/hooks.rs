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

fn hook_candidates(existing: Option<Citation>) -> HookProposals {
    HookProposals {
        candidates: vec![HookCandidate {
            detail: "shell".into(),
            existing_evidence: existing,
            trigger_window: "later when sorting keepsakes".into(),
            earliest_time: Some("2026-10-05T10:00:00Z".into()),
        }],
    }
}

#[test]
fn setup_generation_records_last_setup_turn_and_does_not_establish_new_details() {
    let mut s = CreativeState::default();
    s.accept_hooks(&hook_candidates(None), &[1], &[(1, "ball")], 5, "seed", 2, AT)
        .unwrap();
    assert_eq!(s.hooks[0].status, HookStatus::Proposed);
    assert_eq!(s.hooks[0].created_at, AT);
    assert_eq!(s.last_setup_turn, Some(1));
    assert!(s.ready_hook(2).is_none());
    assert!(
        s.accept_hooks(&hook_candidates(None), &[1], &[(1, "ball")], 5, "seed", 2, AT)
            .is_err()
    );
}

#[test]
fn hook_can_be_invalidated_by_committed_change_and_rejects_blank_trigger_window() {
    let mut state = CreativeState::default();
    let committed = vec![(1, "ball shell"), (2, "finished playing and went home")];
    let mut blank = hook_candidates(Some(citation(1)));
    blank.candidates[0].trigger_window = "   ".into();
    let mut blank_state = state.clone();
    blank_state
        .accept_hooks(&blank, &[1], &committed, 5, "seed", 2, AT)
        .unwrap();
    assert!(blank_state.hooks.is_empty());
    assert_eq!(blank_state.last_setup_turn, Some(1));

    let proposals = hook_candidates(Some(citation(1)));
    state
        .accept_hooks(&proposals, &[1], &committed, 5, "seed", 2, AT)
        .unwrap();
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
    state
        .accept_hooks(
            &hook_candidates(Some(citation(1))),
            &[1],
            &committed,
            5,
            "seed",
            2,
            AT,
        )
        .unwrap();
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
    s.accept_hooks(
        &hook_candidates(Some(citation(1))),
        &[1],
        &committed,
        5,
        "seed",
        2,
        AT,
    )
    .unwrap();
    let id = s.hooks[0].id.clone();
    let ready = FactReview {
        hooks: vec![HookReview {
            id: id.clone(),
            status: HookStatus::Ready,
            evidence: vec![citation(1)],
        }],
        running_gag: None,
        reactive_performed: None,
        environment_performed: None,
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
    s.selected_payoff = Some(nekos::components::planning::drama::events::SelectedPayoff {
        hook_id: id,
        opening: nekos::components::planning::drama::events::Opening {
            beginning: "payoff".into(),
            new_details: vec![],
            actors: vec!["a".into()],
            selection_actors: vec![],
            unresolved: "next".into(),
        },
    });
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
fn ready_payoff_preempts_roll_even_during_cooldown_and_refusal_does_not_replace_it() {
    let mut c = catalog();
    *c.turn_pressure_mut() = 12.0;
    let characters: Vec<_> = c
        .facets()
        .iter()
        .flat_map(|f| f.characters.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut assessment = InterventionAssessment {
        reviews: vec![],
        facts: FactReview::default(),
        activity_turns: vec![],
        required_actors: vec![],
        pending_requests: vec![],
        block_new_reason: None,
        eligibility: characters.iter().map(|a| eligible(a, true)).collect(),
    };
    let mut state = DramaState::default();
    state.cooldown_remaining = 2;
    state.pressure = 3.0;
    state.creative.hooks.push(Hook {
        id: "ready".into(),
        proposal: hook_candidates(None).candidates.remove(0),
        status: HookStatus::Ready,
        evidence: vec![citation(1)],
        ready_since: Some(2),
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
    assert_eq!(
        state.last_trace.as_ref().unwrap()["skip"],
        "ready payoff takes priority"
    );
    state.cooldown_remaining = 0;
    assessment.block_new_reason = Some("玩家明确拒绝新介入".into());
    {
        crate::planning_test_support::advance(
            &state,
            &assessment,
            crate::planning_test_support::Boundary {
                config: &(c).clone().check(&characters).unwrap(),
                player: "嘉祥",
                seed_material: "seed",
                turn: 3,
                at: "2026-10-05T10:00:00Z",
                minutes: 5.0,
            },
        )
        .map(|next| state = next)
    }
    .unwrap();
    assert_eq!(state.creative.ready_hook(3).unwrap().id, "ready");
    assert!(state.directions.is_empty());
    assert_eq!(
        state.last_trace.as_ref().unwrap()["skip"],
        "explicit player rejection/prohibition"
    );
}

#[test]
fn hook_deltas_preserve_establishment_and_recovery_still_needs_new_proof() {
    let mut state = CreativeState::default();
    let committed = vec![(1, "ball shell"), (2, "made a necklace")];
    state
        .accept_hooks(
            &hook_candidates(Some(citation(1))),
            &[1],
            &committed,
            5,
            "seed",
            2,
            AT,
        )
        .unwrap();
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
    let committed = vec![(1, "old turn"), (2, "latest turn")];
    let before = state.clone();
    let out_of_scope = hook_candidates(Some(citation(1)));
    let message = state
        .accept_hooks(&out_of_scope, &[2], &committed, 5, "seed", 3, AT)
        .unwrap_err()
        .to_string();
    assert!(message.contains("target_turns"), "{message}");
    assert_eq!(state, before);

    let make_cfg = |max_active_hooks| nekos::components::planning::drama::events::SetupsConfig {
        candidate_count: 5,
        max_active_hooks,
        history: nekos::components::context::HistoryPolicy::Compact {
            compaction_limit: 65_000,
            retain_turns: 8,
        },
        timeout_seconds: 60,
        instructions: "setup".into(),
    };
    let empty = HookProposals { candidates: vec![] };
    state
        .accept_hooks(&empty, &[2], &committed, 5, "seed", 3, AT)
        .unwrap();
    assert!(state.hooks.is_empty());
    assert_eq!(state.last_setup_turn, Some(2));
    assert!(state.has_setup_capacity(&make_cfg(1)));

    state
        .accept_hooks(
            &hook_candidates(Some(citation(2))),
            &[2],
            &committed,
            5,
            "seed",
            3,
            AT,
        )
        .unwrap();
    assert_eq!(state.active_hook_count(), 1);
    assert!(!state.has_setup_capacity(&make_cfg(1)));
    assert!(state.has_setup_capacity(&make_cfg(2)));
}

#[test]
fn setup_schema_is_turn_invariant_and_sample_rejects_backward_mining() {
    let schema = HookProposals::schema(1).unwrap();
    assert!(
        schema["$defs"]["Citation"]["properties"]["turn"]
            .get("enum")
            .is_none()
    );
    let valid_existing = serde_json::json!({"candidates":[{
        "detail": "shell",
        "existing_evidence": {"turn": 3},
        "trigger_window": "later when sorting keepsakes",
        "earliest_time": null
    }]});
    assert!(jsonschema::validate(&schema, &valid_existing).is_ok());

    let valid_new = serde_json::json!({"candidates":[{
        "detail": "new shell",
        "existing_evidence": null,
        "trigger_window": "later when sorting keepsakes",
        "earliest_time": null
    }]});
    assert!(jsonschema::validate(&schema, &valid_new).is_ok());

    let zero_turn = serde_json::json!({"candidates":[{
        "detail": "zero turn",
        "existing_evidence": {"turn": 0},
        "trigger_window": "later",
        "earliest_time": null
    }]});
    assert!(jsonschema::validate(&schema, &zero_turn).is_err());

    let backward_mining: HookProposals = serde_json::from_value(serde_json::json!({"candidates":[{
        "detail": "old shell",
        "existing_evidence": {"turn": 2},
        "trigger_window": "later",
        "earliest_time": null
    }]}))
    .unwrap();
    assert!(
        backward_mining
            .sample(&[3], [2, 3].into_iter(), 1, "seed", 3)
            .is_err()
    );

    let candidate = serde_json::to_value(&hook_candidates(None).candidates[0]).unwrap();
    let excessive = serde_json::json!({"candidates": [candidate, candidate]});
    assert!(jsonschema::validate(&schema, &excessive).is_err());

    assert!(jsonschema::validate(&schema, &serde_json::json!({"candidates":[]})).is_ok());
}

#[test]
fn setup_candidate_limit_error_preserves_state() {
    let mut state = CreativeState::default();
    let before = state.clone();
    let mut proposals = hook_candidates(None);
    let candidate = proposals.candidates[0].clone();
    proposals.candidates.push(candidate);
    let message = state
        .accept_hooks(&proposals, &[1], &[], 1, "seed", 2, AT)
        .unwrap_err()
        .to_string();
    assert!(message.contains("candidate limit exceeded"));
    assert!(message.contains("maximum=1"));
    assert_eq!(state, before);
}

#[test]
fn empty_payoff_backoff_rotates_and_expires_on_schedule() {
    let mut state = CreativeState::default();
    for (id, ready_since) in [("h1", 1), ("h2", 2)] {
        state.hooks.push(Hook {
            id: id.into(),
            proposal: hook_candidates(None).candidates.remove(0),
            status: HookStatus::Ready,
            evidence: vec![citation(1)],
            ready_since: Some(ready_since),
            payoff_backoff_until_turn: None,
            created_turn: 1,
            created_at: AT.into(),
        });
    }
    assert_eq!(state.ready_hook(3).unwrap().id, "h1");
    state.record_empty_payoff("h1", 3, 3);
    // Backoff rotates to h2 until turn 6.
    assert_eq!(state.ready_hook(4).unwrap().id, "h2");
    state.record_empty_payoff("h2", 4, 3);
    // Both hooks backed off on turn 5 -> none blocks ordinary scheduling.
    assert!(state.ready_hook(5).is_none());
    // h1 expires at turn 6.
    assert_eq!(state.ready_hook(6).unwrap().id, "h1");
}

#[test]
fn comedy_escalation_and_reactive_and_high_pressure_ordinary_preempt_payoff() {
    use nekos::components::planning::drama::events::{
        ReactiveGateVerdict, ReactiveToneCategory, RunningGag, RunningGagOrigin, RunningGagStatus,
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
        required_actors: vec![],
        pending_requests: vec![],
        block_new_reason: None,
        eligibility: characters.iter().map(|a| eligible(a, true)).collect(),
    };

    let make_ready_hook = || Hook {
        id: "ready-hook".into(),
        proposal: hook_candidates(None).candidates.remove(0),
        status: HookStatus::Ready,
        evidence: vec![citation(1)],
        ready_since: Some(1),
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
    let (after_esc, ()) = crate::planning_test_support::advance_with_reactive_gate(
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
        None,
        |_| (),
    )
    .unwrap();
    assert_eq!(
        after_esc.creative.running_gag.as_ref().map(|g| g.status),
        Some(RunningGagStatus::Active)
    );
    assert!(after_esc.creative.ended_running_gags.is_empty());

    // 2. ReactiveComedy > high-pressure draw_ordinary > Payoff.
    let mut s_react = DramaState::default();
    s_react.pressure = 10.0;
    s_react.creative.hooks.push(make_ready_hook());
    let gate = ReactiveGateVerdict {
        should_trigger: true,
        tone_category: ReactiveToneCategory::Riffable,
    };
    let (after_react, ()) = crate::planning_test_support::advance_with_reactive_gate(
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
        |_| (),
    )
    .unwrap();
    assert_eq!(
        after_react.last_trace.as_ref().unwrap()["skip"],
        "reactive comedy takes priority"
    );
    assert!(after_react.directions.is_empty());

    // 3. Low pressure: Payoff takes priority, but pressure still accumulates.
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
    assert_eq!(
        after_low.last_trace.as_ref().unwrap()["skip"],
        "ready payoff takes priority"
    );
    assert!((after_low.pressure - 3.0).abs() < 1e-9);

    // 4. High pressure (>= ordinary_priority_pressure): draw_ordinary preempts Payoff.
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
    assert!(after_high.last_trace.as_ref().unwrap()["skip"].is_null());

    // 5. Solo player foreground (no non-player NPC): Payoff must be skipped instead of firing a doomed call.
    let solo_assessment = InterventionAssessment {
        reviews: vec![],
        facts: FactReview::default(),
        activity_turns: vec![],
        required_actors: vec![],
        pending_requests: vec![],
        block_new_reason: None,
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
    assert_ne!(
        after_solo.last_trace.as_ref().unwrap()["skip"],
        "ready payoff takes priority"
    );
    assert_eq!(after_solo.creative.hooks[0].payoff_backoff_until_turn, None);
}
