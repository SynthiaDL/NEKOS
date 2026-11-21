use super::support::{catalog, citation, eligible, event};
use nekos::components::planning::drama::DramaState;
use nekos::components::planning::drama::InterventionAssessment;
use nekos::components::planning::drama::events::Citation;
use nekos::components::planning::drama::events::CreativeState;
use nekos::components::planning::drama::events::EventHooks;
use nekos::components::planning::drama::events::EventStatus;
use nekos::components::planning::drama::events::FactReview;
use nekos::components::planning::drama::events::Hook;
use nekos::components::planning::drama::events::HookCandidate;
use nekos::components::planning::drama::events::HookProposals;
use nekos::components::planning::drama::events::HookReview;
use nekos::components::planning::drama::events::HookStatus;

fn hook_candidates(existing: Option<Citation>) -> HookProposals {
    HookProposals {
        events: vec![EventHooks {
            event_id: "actual-1".into(),
            candidates: vec![HookCandidate {
                detail: "shell".into(),
                existing_evidence: existing,
                future_direction: "make a necklace".into(),
                earliest_time: Some("2026-10-05T10:00:00Z".into()),
                required_conditions: vec!["shell retained".into()],
                invalidating_conditions: vec!["shell lost".into()],
            }],
        }],
    }
}

#[test]
fn setup_generation_is_once_per_actual_close_and_does_not_establish_new_details() {
    let mut s = CreativeState {
        events: vec![event(EventStatus::Completed)],
        ..Default::default()
    };
    s.accept_hooks(&hook_candidates(None), &[(1, "ball")], 5, "seed", 2)
        .unwrap();
    assert_eq!(s.hooks[0].status, HookStatus::Proposed);
    assert!(s.ready_hook(2).is_none());
    assert!(s.closed_unattempted().is_empty());
    assert!(
        s.accept_hooks(&hook_candidates(None), &[(1, "ball")], 5, "seed", 2)
            .is_err()
    );
}

#[test]
fn hook_can_have_no_condition_checklist_and_be_invalidated_by_committed_change() {
    let mut state = CreativeState {
        events: vec![event(EventStatus::Completed)],
        ..Default::default()
    };
    let committed = vec![(1, "ball shell"), (2, "finished playing and went home")];
    let mut proposals = hook_candidates(Some(citation(1)));
    proposals.events[0].candidates[0]
        .required_conditions
        .clear();
    proposals.events[0].candidates[0]
        .invalidating_conditions
        .clear();
    state
        .accept_hooks(&proposals, &committed, 5, "seed", 2)
        .unwrap();
    assert_eq!(state.hooks.len(), 1);
    let review = FactReview {
        hooks: vec![HookReview {
            id: state.hooks[0].id.clone(),
            status: HookStatus::Invalidated,
            evidence: vec![citation(2)],
            reason: "the original play opportunity ended when everyone went home".into(),
        }],
        ..Default::default()
    };
    state
        .reconcile(
            &review,
            &committed,
            &["a".into()],
            "2026-10-04T10:00:00Z",
            3,
        )
        .unwrap();
    assert_eq!(state.hooks[0].status, HookStatus::Invalidated);
    assert!(state.ready_hook(3).is_none());
}

#[test]
fn invalidation_requires_committed_evidence_and_failure_preserves_hook() {
    let mut state = CreativeState {
        events: vec![event(EventStatus::Completed)],
        ..Default::default()
    };
    let committed = [(1, "ball shell"), (2, "opportunity ended")];
    state
        .accept_hooks(
            &hook_candidates(Some(citation(1))),
            &committed,
            5,
            "seed",
            2,
        )
        .unwrap();
    let before = state.clone();
    let mut review = FactReview {
        hooks: vec![HookReview {
            id: state.hooks[0].id.clone(),
            status: HookStatus::Invalidated,
            evidence: vec![],
            reason: "opportunity ended".into(),
        }],
        ..Default::default()
    };
    assert!(
        state
            .reconcile(
                &review,
                &committed,
                &["a".into()],
                "2026-10-05T10:00:00Z",
                3
            )
            .is_err()
    );
    assert_eq!(state, before);
    review.hooks[0].evidence = vec![citation(99)];
    assert!(
        state
            .reconcile(
                &review,
                &committed,
                &["a".into()],
                "2026-10-05T10:00:00Z",
                3
            )
            .is_err()
    );
    assert_eq!(state, before);
    review.hooks[0].evidence = vec![citation(2)];
    state
        .reconcile(
            &review,
            &committed,
            &["a".into()],
            "2026-10-05T10:00:00Z",
            3,
        )
        .unwrap();
    assert_eq!(state.hooks[0].status, HookStatus::Invalidated);
}

#[test]
fn payoff_requires_established_evidence_time_and_new_final_unfolding() {
    let mut s = CreativeState {
        events: vec![event(EventStatus::Completed)],
        ..Default::default()
    };
    let committed = vec![(1, "ball shell"), (2, "made a necklace")];
    s.accept_hooks(
        &hook_candidates(Some(citation(1))),
        &committed,
        5,
        "seed",
        2,
    )
    .unwrap();
    let id = s.hooks[0].id.clone();
    let ready = FactReview {
        event_updates: vec![],
        events: vec![],
        hooks: vec![HookReview {
            id: id.clone(),
            status: HookStatus::Ready,
            evidence: vec![citation(1)],
            reason: "has shell".into(),
        }],
        running_gag: None,
        reactive_performed: None,
        environment_performed: None,
        wish_performed: None,
    };
    assert!(
        s.reconcile(&ready, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
            .is_err()
    );
    s.reconcile(&ready, &committed, &["a".into()], "2026-10-05T10:00:00Z", 3)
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
        s.reconcile(
            &recovered,
            &committed,
            &["a".into()],
            "2026-10-05T10:00:00Z",
            3
        )
        .is_err()
    );
    recovered.hooks[0].evidence.push(citation(2));
    s.reconcile(
        &recovered,
        &committed,
        &["a".into()],
        "2026-10-05T10:00:00Z",
        3,
    )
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
        event_id: "closed".into(),
        proposal: hook_candidates(None).events.remove(0).candidates.remove(0),
        status: HookStatus::Ready,
        evidence: vec![citation(1)],
        ready_since: Some(2),
        payoff_backoff_until_turn: None,
        created_turn: 1,
        reason: "conditions met".into(),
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
    let mut state = CreativeState {
        events: vec![event(EventStatus::Completed)],
        ..CreativeState::default()
    };
    let committed = vec![(1, "ball shell"), (2, "made a necklace")];
    state
        .accept_hooks(
            &hook_candidates(Some(citation(1))),
            &committed,
            5,
            "seed",
            2,
        )
        .unwrap();
    let id = state.hooks[0].id.clone();
    state
        .reconcile(
            &FactReview::default(),
            &committed,
            &["a".into()],
            "2026-10-05T10:00:00Z",
            3,
        )
        .unwrap();
    let mut review = FactReview {
        hooks: vec![HookReview {
            id,
            status: HookStatus::Ready,
            evidence: vec![],
            reason: "time and conditions satisfied".into(),
        }],
        ..FactReview::default()
    };
    state
        .reconcile(
            &review,
            &committed,
            &["a".into()],
            "2026-10-05T10:00:00Z",
            3,
        )
        .unwrap();
    assert_eq!(state.hooks[0].evidence, vec![citation(1)]);
    review.hooks[0].status = HookStatus::Recovered;
    let before = state.clone();
    assert!(
        state
            .reconcile(
                &review,
                &committed,
                &["a".into()],
                "2026-10-05T10:00:00Z",
                3
            )
            .is_err()
    );
    assert_eq!(state, before);
    review.hooks[0].evidence = vec![citation(2)];
    state
        .reconcile(
            &review,
            &committed,
            &["a".into()],
            "2026-10-05T10:00:00Z",
            3,
        )
        .unwrap();
    assert_eq!(state.hooks[0].evidence.len(), 2);
}

#[test]
fn setup_coverage_errors_identify_missing_unexpected_and_duplicate_ids_without_mutation() {
    let mut old = event(EventStatus::Completed);
    old.id = "old-outing".into();
    let mut current = event(EventStatus::Interrupted);
    current.id = "recent-show".into();
    let mut active = event(EventStatus::Waiting);
    active.id = "snack-invitation".into();
    let mut state = CreativeState {
        events: vec![old, current, active],
        ..Default::default()
    };
    let before = state.clone();
    let proposals = HookProposals {
        events: vec![
            EventHooks {
                event_id: "recent-show".into(),
                candidates: vec![],
            },
            EventHooks {
                event_id: "recent-show".into(),
                candidates: vec![],
            },
            EventHooks {
                event_id: "snack-invitation".into(),
                candidates: vec![],
            },
        ],
    };
    let message = state
        .accept_hooks(&proposals, &[], 5, "seed", 3)
        .unwrap_err()
        .to_string();
    assert!(message.contains("missing=[\"old-outing\"]"), "{message}");
    assert!(
        message.contains("unexpected=[\"snack-invitation\"]"),
        "{message}"
    );
    assert!(
        message.contains("duplicates={\"recent-show\"}"),
        "{message}"
    );
    assert!(message.contains("candidates=[]"));
    assert_eq!(state, before);
    let empty = HookProposals {
        events: vec![
            EventHooks {
                event_id: "old-outing".into(),
                candidates: vec![],
            },
            EventHooks {
                event_id: "recent-show".into(),
                candidates: vec![],
            },
        ],
    };
    state.accept_hooks(&empty, &[], 5, "seed", 3).unwrap();
    assert!(state.hooks.is_empty());
    assert!(state.closed_unattempted().is_empty());
    assert_eq!(state.setup_attempted_event_ids.len(), 2);
}

#[test]
fn setup_schema_binds_ids_count_and_candidate_limit_but_semantics_check_duplicate_ids() {
    let schema = HookProposals::schema(&["old-outing", "recent-show"], 1).unwrap();
    let good = serde_json::json!({"events":[
        {"event_id":"old-outing","candidates":[]},
        {"event_id":"recent-show","candidates":[]}
    ]});
    assert!(jsonschema::validate(&schema, &good).is_ok());
    let mut missing = good.clone();
    missing["events"].as_array_mut().unwrap().pop();
    assert!(jsonschema::validate(&schema, &missing).is_err());
    let mut active = good.clone();
    active["events"][0]["event_id"] = serde_json::json!("snack-invitation");
    assert!(jsonschema::validate(&schema, &active).is_err());
    let candidate = serde_json::to_value(&hook_candidates(None).events[0].candidates[0]).unwrap();
    let mut excessive = good;
    excessive["events"][0]["candidates"] = serde_json::json!([candidate, candidate]);
    assert!(jsonschema::validate(&schema, &excessive).is_err());
    assert!(
        jsonschema::validate(
            &HookProposals::schema(&[], 1).unwrap(),
            &serde_json::json!({"events":[]})
        )
        .is_ok()
    );
}

#[test]
fn setup_candidate_limit_error_is_distinct_from_event_coverage() {
    let mut state = CreativeState {
        events: vec![event(EventStatus::Completed)],
        ..Default::default()
    };
    let before = state.clone();
    let mut proposals = hook_candidates(None);
    let candidate = proposals.events[0].candidates[0].clone();
    proposals.events[0].candidates.push(candidate);
    let message = state
        .accept_hooks(&proposals, &[], 1, "seed", 2)
        .unwrap_err()
        .to_string();
    assert!(message.contains("candidate limit exceeded"));
    assert!(message.contains("actual-1"));
    assert!(message.contains("maximum=1"));
    assert_eq!(state, before);
}

#[test]
fn empty_payoff_backoff_rotates_and_expires_on_schedule() {
    let mut state = CreativeState::default();
    for (id, ready_since) in [("h1", 1), ("h2", 2)] {
        state.hooks.push(Hook {
            id: id.into(),
            event_id: "ev".into(),
            proposal: hook_candidates(None).events.remove(0).candidates.remove(0),
            status: HookStatus::Ready,
            evidence: vec![citation(1)],
            ready_since: Some(ready_since),
            payoff_backoff_until_turn: None,
            created_turn: 1,
            reason: "ready".into(),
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
        event_id: "closed".into(),
        proposal: hook_candidates(None).events.remove(0).candidates.remove(0),
        status: HookStatus::Ready,
        evidence: vec![citation(1)],
        ready_since: Some(1),
        payoff_backoff_until_turn: None,
        created_turn: 1,
        reason: "ready".into(),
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
        hook_summary: Some("funny slip".into()),
        prohibition_reason: None,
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
}
