use nekos::{drama::*, drama_events::*, drama_realization::*};

fn catalog() -> DramaConfig {
    nekos::prompt_config::PromptConfig::load(std::path::Path::new("prompts.toml"))
        .unwrap()
        .drama_designer
        .unwrap()
}
fn eligible(name: &str, available: bool) -> Eligibility {
    Eligibility {
        actor: name.into(),
        available,
        perception_basis: "visible".into(),
        exclusions: vec![],
    }
}
#[test]
fn profiles_require_actual_counterparts_and_never_summon_offscreen_family() {
    let c = catalog();
    let f = c.facets.iter().find(|f| f.id == "vanilla_3").unwrap();
    let pool = vec![eligible("香草", true), eligible("巧克力", false)];
    assert!(legal_profiles(f, "香草", &pool, "嘉祥").is_empty());
    let pool = vec![eligible("香草", true), eligible("巧克力", true)];
    for seed in 0..100 {
        let s = sample(f, "香草", &pool, "嘉祥", &seed.to_string());
        assert_eq!(s.counterpart.as_deref(), Some("巧克力"));
        assert!(!s.player_dependent);
    }
}
#[test]
fn independent_personal_profiles_allow_solo_and_player_only_when_explicit() {
    let c = catalog();
    let pool = vec![eligible("红豆", true)];
    let f = c.facets.iter().find(|f| f.id == "azuki_2").unwrap();
    for n in 0..100 {
        let s = sample(f, "红豆", &pool, "嘉祥", &n.to_string());
        assert!(s.counterpart.is_none());
        assert_ne!(s.scale, Scale::Interaction);
    }
    let f = c.facets.iter().find(|f| f.id == "azuki_3").unwrap();
    let s = sample(f, "红豆", &pool, "嘉祥", "one");
    assert_eq!(s.counterpart.as_deref(), Some("嘉祥"));
    assert!(s.player_dependent);
}
#[test]
fn profile_scale_is_not_weighted_by_number_of_relation_options() {
    let c = catalog();
    let f = c.facets.iter().find(|f| f.id == "chocola_1").unwrap();
    let pool = vec![eligible("巧克力", true), eligible("香草", true)];
    let mut counts = [0; 3];
    for n in 0..3000 {
        let s = sample(f, "巧克力", &pool, "嘉祥", &n.to_string());
        counts[match s.scale {
            Scale::Moment => 0,
            Scale::Interaction => 1,
            Scale::EventOpening => 2,
        }] += 1;
        assert_eq!(s, sample(f, "巧克力", &pool, "嘉祥", &n.to_string()));
    }
    assert!(counts.iter().all(|n| (850..1150).contains(n)));
}
fn citation(turn: usize, text: &str) -> Citation {
    Citation {
        turn,
        quote: text.into(),
    }
}
fn event(status: EventStatus) -> ActualEvent {
    ActualEvent {
        id: "actual-1".into(),
        source_direction: None,
        actors: vec!["a".into()],
        cause: "found a ball".into(),
        matter: "retrieve the ball".into(),
        changes: vec![],
        unresolved: if status == EventStatus::Active {
            vec!["retrieve".into()]
        } else {
            vec![]
        },
        player_dependency: None,
        status,
        evidence: vec![citation(1, "ball")],
    }
}
#[test]
fn actual_events_survive_slot_exit_and_only_committed_text_can_register_them() {
    let mut s = CreativeState::default();
    let committed = vec![(1, "ball".into())];
    let r = FactReview {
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
        .is_err()
    );
    assert_eq!(s, before);
    let mut bad = r;
    bad.events[0].evidence = vec![citation(2, "uncommitted")];
    assert!(
        s.reconcile(&bad, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
            .is_err()
    );
    assert_eq!(s, before);
}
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
    s.accept_hooks(&hook_candidates(None), &[(1, "ball".into())], 5, "seed", 2)
        .unwrap();
    assert_eq!(s.hooks[0].status, HookStatus::Proposed);
    assert!(s.ready_hook().is_none());
    assert!(s.closed_unattempted().is_empty());
    assert!(
        s.accept_hooks(&hook_candidates(None), &[(1, "ball".into())], 5, "seed", 2)
            .is_err()
    );
}
#[test]
fn payoff_requires_established_evidence_time_and_new_final_unfolding() {
    let mut s = CreativeState {
        events: vec![event(EventStatus::Completed)],
        ..Default::default()
    };
    let committed = vec![(1, "ball shell".into()), (2, "made a necklace".into())];
    s.accept_hooks(
        &hook_candidates(Some(citation(1, "shell"))),
        &committed,
        5,
        "seed",
        2,
    )
    .unwrap();
    let id = s.hooks[0].id.clone();
    let ready = FactReview {
        events: vec![],
        hooks: vec![HookReview {
            id: id.clone(),
            status: HookStatus::Ready,
            evidence: vec![citation(1, "shell")],
            reason: "has shell".into(),
        }],
    };
    assert!(
        s.reconcile(&ready, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
            .is_err()
    );
    s.reconcile(&ready, &committed, &["a".into()], "2026-10-05T10:00:00Z", 3)
        .unwrap();
    assert_eq!(s.ready_hook().unwrap().id, id);
    let mut recovered = ready;
    recovered.hooks[0].status = HookStatus::Recovered;
    s.selected_payoff = Some(id);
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
    recovered.hooks[0]
        .evidence
        .push(citation(2, "made a necklace"));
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
fn scene_focus_is_rejected_and_no_longer_part_of_three_dimension_schema() {
    let schema = serde_json::to_string(&schemars::schema_for!(Metrics)).unwrap();
    assert!(!schema.contains("scene_focus"));
    assert!(serde_json::from_value::<Metrics>(serde_json::json!({"expression":"mostly_changing","persona_facets":"mostly_changing","interaction_topology":"mostly_changing","scene_focus":"mostly_repeating"})).is_err());
}

#[test]
fn ready_payoff_preempts_roll_even_during_cooldown_and_refusal_does_not_replace_it() {
    let mut c = catalog();
    c.turn_pressure = 12.0;
    let characters: Vec<_> = c
        .facets
        .iter()
        .flat_map(|f| f.characters.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut assessment = InterventionAssessment {
        metrics: None,
        reviews: vec![],
        facts: FactReview::default(),
        block_new_reason: None,
        eligibility: characters.iter().map(|a| eligible(a, true)).collect(),
        modes: [
            Mode::Branch,
            Mode::Insert,
            Mode::Interrupt,
            Mode::NaturalTransition,
        ]
        .into_iter()
        .map(|mode| ModeEligibility {
            mode,
            available: true,
            exclusion_reason: None,
        })
        .collect(),
    };
    let mut state = InterventionState {
        cooldown_remaining: 2,
        pressure: 3.0,
        ..InterventionState::default()
    };
    state.creative.hooks.push(Hook {
        id: "ready".into(),
        event_id: "closed".into(),
        proposal: hook_candidates(None).events.remove(0).candidates.remove(0),
        status: HookStatus::Ready,
        evidence: vec![citation(1, "shell")],
        ready_since: Some(2),
        created_turn: 1,
        reason: "conditions met".into(),
    });
    state
        .advance(
            &c,
            &assessment,
            &characters,
            "嘉祥",
            "seed",
            2,
            "2026-10-05T10:00:00Z",
            5.0,
            &[1],
        )
        .unwrap();
    assert!(state.history.is_empty());
    assert!(state.pending_allocation.is_none());
    assert_eq!(
        state.last_trace.as_ref().unwrap()["skip"],
        "ready payoff takes priority"
    );
    state.cooldown_remaining = 0;
    assessment.block_new_reason = Some("玩家明确拒绝新介入".into());
    state
        .advance(
            &c,
            &assessment,
            &characters,
            "嘉祥",
            "seed",
            3,
            "2026-10-05T10:00:00Z",
            5.0,
            &[1, 2],
        )
        .unwrap();
    assert_eq!(state.creative.ready_hook().unwrap().id, "ready");
    assert!(state.history.is_empty());
    assert!(state.pending_allocation.is_none());
    assert_eq!(
        state.last_trace.as_ref().unwrap()["skip"],
        "explicit player rejection/prohibition"
    );
}
