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
        exclusions: vec![],
        active_facets: vec![],
        present: false,
    }
}

#[test]
fn payoff_accepts_tea_care_initiator_without_a_facet_draw_and_checks_participants() {
    let foreground = vec!["红豆".into(), "嘉祥".into()];
    let mut opening = Opening {
        beginning: "红豆拿起煎茶壶，询问嘉祥要不要续杯。".into(),
        new_details: vec![],
        actors: foreground.clone(),
        selection_actors: vec!["红豆".into()],
        unresolved: "嘉祥是否需要续茶".into(),
    };
    assert!(opening.validate_payoff(&foreground));
    assert!(!opening.validate(&foreground, &[]));
    assert!(opening.validate(&foreground, &["红豆".into()]));
    opening.selection_actors.push("红豆".into());
    assert!(!opening.validate_payoff(&foreground));
    opening.selection_actors = vec!["时雨".into()];
    assert!(!opening.validate_payoff(&foreground));
    opening.actors.push("时雨".into());
    assert!(!opening.validate_payoff(&foreground));
    opening.actors = foreground.clone();
    opening.selection_actors.clear();
    assert!(opening.validate_payoff(&foreground));
    opening.unresolved.clear();
    assert!(!opening.validate_payoff(&foreground));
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
    let mut f = c.facets.iter().find(|f| f.id == "azuki_2").unwrap().clone();
    for p in &mut f.profiles {
        p.target = Target::SceneNpc;
    }
    for n in 0..100 {
        let s = sample(&f, "红豆", &pool, "嘉祥", &n.to_string());
        assert!(s.counterpart.is_none());
    }
    let f = c.facets.iter().find(|f| f.id == "azuki_3").unwrap();
    let s = sample(f, "红豆", &pool, "嘉祥", "one");
    assert_eq!(s.counterpart.as_deref(), Some("嘉祥"));
    assert!(s.player_dependent);
}

#[test]
fn scene_participant_adds_player_without_changing_profile_draws() {
    let c = catalog();
    let f = c
        .facets
        .iter()
        .find(|f| f.id == "vanilla_preference")
        .unwrap();
    let mut npc_only = f.clone();
    for p in &mut npc_only.profiles {
        p.target = Target::SceneNpc;
    }
    let pool = vec![
        eligible("香草", true),
        eligible("巧克力", true),
        eligible("枫", true),
        eligible("椰子", false),
    ];
    let mut saw_player = false;
    let mut saw_npc = false;
    let mut saw_solo = false;
    for n in 0..256 {
        let seed = n.to_string();
        let before = sample(&npc_only, "香草", &pool, "嘉祥", &seed);
        let after = sample(f, "香草", &pool, "嘉祥", &seed);
        assert_eq!(before.scale, after.scale);
        assert_eq!(before.required, after.required);
        if before.relation.is_some() && after.relation.is_some() {
            assert_eq!(before.relation, after.relation);
        }
        assert_eq!(
            after.player_dependent,
            after.counterpart.as_deref() == Some("嘉祥")
        );
        match after.counterpart.as_deref() {
            Some("嘉祥") => saw_player = true,
            Some("巧克力" | "枫") => saw_npc = true,
            None => {
                assert!(!after.required);
                saw_solo = true;
            }
            other => panic!("unexpected counterpart: {other:?}"),
        }
    }
    assert!(saw_player && saw_npc && saw_solo);
    // The player remains available when no NPC counterpart is available.
    let solo_pool = vec![eligible("香草", true)];
    assert_eq!(
        legal_profiles(f, "香草", &solo_pool, "嘉祥").len(),
        f.profiles.len()
    );
}

#[test]
fn production_targets_preserve_specific_relationships_and_reach_characterizations() {
    let c = catalog();
    for (id, target) in [
        ("maple_3", Target::Player),
        ("shigure_3", Target::SceneNpc),
        ("azuki_5", Target::SceneNpc),
        ("vanilla_3", Target::Specific("巧克力".into())),
        ("cinnamon_4", Target::Specific("枫".into())),
    ] {
        let f = c.facets.iter().find(|f| f.id == id).unwrap();
        assert!(f.profiles.iter().all(|p| p.target == target), "{id}");
    }
    let pool: Vec<_> = [
        "巧克力",
        "香草",
        "红豆",
        "椰子",
        "枫",
        "桂",
        "水无月时雨",
        "草莓",
    ]
    .into_iter()
    .map(|name| eligible(name, true))
    .collect();
    for candidate in &c.characterizations.candidates {
        let f = c
            .facets
            .iter()
            .find(|f| f.id == candidate.facet_id)
            .unwrap();
        assert!(
            (0..256).any(|n| {
                sample(f, &candidate.actor, &pool, "嘉祥", &n.to_string())
                    .counterpart
                    .as_deref()
                    == Some(candidate.counterpart.as_str())
            }),
            "unreachable characterization: {}",
            candidate.id
        );
    }
}

#[test]
fn sister_counterparts_get_half_of_interactions_in_both_directions() {
    let c = catalog();
    let mut f = c.facets[0].clone();
    f.impact = Impact::SingleOrMultiBeat;
    f.profiles = vec![Profile {
        scale: Scale::SingleBeat,
        scale_weight: 1,
        relation_weight: 1,
        required: true,
        relation: Relation::Interaction,
        target: Target::SceneNpc,
    }];
    let names = ["巧克力", "香草", "红豆", "椰子", "枫", "桂"];
    let pool: Vec<_> = names.iter().map(|name| eligible(name, true)).collect();
    for (actor, sister) in [
        ("巧克力", "香草"),
        ("香草", "巧克力"),
        ("红豆", "椰子"),
        ("椰子", "红豆"),
        ("枫", "桂"),
        ("桂", "枫"),
    ] {
        let mut counts = std::collections::BTreeMap::new();
        for seed in 0..4000 {
            let s = sample(&f, actor, &pool, "嘉祥", &seed.to_string());
            let target = s.counterpart.unwrap();
            assert_ne!(target, actor);
            *counts.entry(target).or_insert(0) += 1;
        }
        assert_eq!(counts.len(), 5);
        assert!(
            (1800..2200).contains(&counts[sister]),
            "{actor}: {counts:?}"
        );
        for (name, count) in &counts {
            if name != sister {
                assert!((380..620).contains(count), "{actor}: {counts:?}");
            }
        }
    }

    // Optional profiles retain their original 1/(named targets + 1) solo rate.
    f.profiles[0].required = false;
    let mut solo = 0;
    let mut sister = 0;
    for seed in 0..6000 {
        match sample(&f, "香草", &pool, "嘉祥", &seed.to_string())
            .counterpart
            .as_deref()
        {
            None => solo += 1,
            Some("巧克力") => sister += 1,
            Some(_) => {}
        }
    }
    assert!((850..1150).contains(&solo));
    assert!((2300..2700).contains(&sister));

    // An unavailable sister gets no draw; remaining candidates stay uniform.
    f.profiles[0].required = true;
    let mut pool = pool;
    pool.iter_mut()
        .find(|e| e.actor == "巧克力")
        .unwrap()
        .available = false;
    let mut counts = std::collections::BTreeMap::new();
    for seed in 0..4000 {
        let s = sample(&f, "香草", &pool, "嘉祥", &seed.to_string());
        *counts.entry(s.counterpart.unwrap()).or_insert(0) += 1;
    }
    assert_eq!(counts.len(), 4);
    assert!(counts.values().all(|count| (850..1150).contains(count)));
}

#[test]
fn profile_scale_is_not_weighted_by_number_of_relation_options() {
    let c = catalog();
    let f = c.facets.iter().find(|f| f.id == "chocola_1").unwrap();
    let pool = vec![eligible("巧克力", true), eligible("香草", true)];
    let mut counts = [0; 2];
    for n in 0..3000 {
        let s = sample(f, "巧克力", &pool, "嘉祥", &n.to_string());
        counts[match s.scale {
            Scale::SingleBeat => 0,
            Scale::MultiBeat => 1,
        }] += 1;
        assert_eq!(s, sample(f, "巧克力", &pool, "嘉祥", &n.to_string()));
    }
    assert!(counts.iter().all(|n| (1300..1700).contains(n)));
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
#[allow(clippy::too_many_lines)]
fn paused_activity_preserves_requests_resumes_with_evidence_and_closes_normally() {
    let committed = vec![
        (1, "playing".into()),
        (2, "handed back rope".into()),
        (3, "playing again".into()),
        (4, "stopped".into()),
    ];
    let mut original = event(EventStatus::Active);
    original.unresolved = vec![
        "requested role swap".into(),
        "said she would return after eating".into(),
    ];
    let mut state = CreativeState::default();
    state
        .reconcile(
            &FactReview {
                events: vec![original.clone()],
                ..Default::default()
            },
            &committed,
            &["a".into()],
            "2026-10-14T10:00:00Z",
            2,
        )
        .unwrap();
    let mut update = EventUpdate::from(original);
    update.status = EventStatus::Paused;
    update.changes = vec!["handed back rope".into()];
    update.evidence = vec![citation(2, "")];
    let mut review = FactReview {
        event_updates: vec![update],
        ..Default::default()
    };
    state
        .reconcile(
            &review,
            &committed,
            &["a".into()],
            "2026-10-14T10:00:00Z",
            3,
        )
        .unwrap();
    assert_eq!(state.events[0].status, EventStatus::Paused);
    assert_eq!(state.events[0].unresolved.len(), 2);
    assert!(state.closed_unattempted().is_empty());
    let paused = state.clone();
    review.event_updates[0].status = EventStatus::Active;
    review.event_updates[0].unresolved.clear();
    review.event_updates[0].evidence.clear();
    assert!(
        state
            .reconcile(
                &review,
                &committed,
                &["a".into()],
                "2026-10-14T10:00:00Z",
                4
            )
            .is_err()
    );
    assert_eq!(state, paused);
    review.event_updates[0].evidence = vec![citation(99, "")];
    assert!(
        state
            .reconcile(
                &review,
                &committed,
                &["a".into()],
                "2026-10-14T10:00:00Z",
                4
            )
            .is_err()
    );
    assert_eq!(state, paused);
    review.event_updates[0].evidence = vec![citation(3, "")];
    review.event_updates[0].changes = vec!["playing again; swapped roles".into()];
    state
        .reconcile(
            &review,
            &committed,
            &["a".into()],
            "2026-10-14T10:00:00Z",
            4,
        )
        .unwrap();
    assert_eq!(state.events[0].status, EventStatus::Active);
    assert!(state.events[0].unresolved.is_empty());
    review.event_updates[0].status = EventStatus::Completed;
    review.event_updates[0].evidence = vec![citation(4, "")];
    state
        .reconcile(
            &review,
            &committed,
            &["a".into()],
            "2026-10-14T10:00:00Z",
            5,
        )
        .unwrap();
    assert_eq!(state.closed_unattempted().len(), 1);
    let closed = state.clone();
    review.event_updates[0].status = EventStatus::Paused;
    assert!(
        state
            .reconcile(
                &review,
                &committed,
                &["a".into()],
                "2026-10-14T10:00:00Z",
                5
            )
            .is_err()
    );
    assert_eq!(state, closed);
}

#[test]
fn activities_need_no_invented_pending_request_and_old_worlds_still_decode() {
    for status in [EventStatus::Active, EventStatus::Paused] {
        let mut activity = event(status);
        activity.unresolved.clear();
        activity.evidence[0].quote.clear();
        let mut state = CreativeState::default();
        state
            .reconcile(
                &FactReview {
                    events: vec![activity],
                    ..Default::default()
                },
                &[(1, "ball".into())],
                &["a".into()],
                "2026-10-14T10:00:00Z",
                2,
            )
            .unwrap();
        let mut world = nekos::world::WorldState::default();
        world.drama.as_mut().unwrap().creative = state;
        let stored = serde_json::to_string(&world).unwrap();
        assert_eq!(nekos::world::WorldState::decode(&stored).unwrap(), world);
    }
    // Existing v16 fields and status spellings require no data migration.
    let mut legacy = event(EventStatus::Active);
    legacy.evidence[0].quote.clear();
    let encoded = serde_json::to_value(&legacy).unwrap();
    assert_eq!(encoded["status"], "active");
    assert_eq!(
        serde_json::from_value::<ActualEvent>(encoded).unwrap(),
        legacy
    );
    let mut waiting = event(EventStatus::Waiting);
    waiting.player_dependency = Some("player decides".into());
    assert!(
        CreativeState::default()
            .reconcile(
                &FactReview {
                    events: vec![waiting],
                    ..Default::default()
                },
                &[(1, "ball".into())],
                &["a".into()],
                "2026-10-14T10:00:00Z",
                2
            )
            .is_err()
    );
}
#[test]
fn actual_events_survive_slot_exit_and_only_committed_text_can_register_them() {
    let mut s = CreativeState::default();
    let committed = vec![(1, "ball".into())];
    let r = FactReview {
        event_updates: vec![],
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
        .is_ok()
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
fn hook_can_have_no_condition_checklist_and_be_invalidated_by_committed_change() {
    let mut state = CreativeState {
        events: vec![event(EventStatus::Completed)],
        ..Default::default()
    };
    let committed = vec![
        (1, "ball shell".into()),
        (2, "finished playing and went home".into()),
    ];
    let mut proposals = hook_candidates(Some(citation(1, "shell")));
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
            evidence: vec![citation(2, "finished playing and went home")],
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
    assert!(state.ready_hook().is_none());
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
        event_updates: vec![],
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
fn metrics_are_per_actor_and_obsolete_global_schema_is_rejected() {
    let schema = serde_json::to_string(&schemars::schema_for!(Metrics)).unwrap();
    assert!(!schema.contains("scene_focus"));
    assert!(!schema.contains("expression"));
    assert!(!schema.contains("interaction_topology"));
    assert!(schema.contains("ActorMetrics"));
    assert!(!schema.contains("quote"));
    let legacy: MetricEvidence =
        serde_json::from_value(serde_json::json!({"turn": 19, "quote": "legacy excerpt"})).unwrap();
    assert_eq!(
        serde_json::to_value(legacy).unwrap(),
        serde_json::json!({"turn": 19})
    );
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
        characterizations: vec![],
        metrics: None,
        reviews: vec![],
        facts: FactReview::default(),
        topology_turns: vec![],
        required_actors: vec![],
        pending_requests: vec![],
        block_new_reason: None,
        eligibility: characters.iter().map(|a| eligible(a, true)).collect(),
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

#[test]
fn event_deltas_preserve_stable_fields_and_append_only_new_history() {
    let mut state = CreativeState::default();
    let committed = vec![(1, "ball".into()), (2, "retrieved ball".into())];
    state
        .reconcile(
            &FactReview {
                events: vec![event(EventStatus::Active)],
                ..FactReview::default()
            },
            &committed,
            &["a".into()],
            "2026-10-04T10:00:00Z",
            2,
        )
        .unwrap();
    let mut delta = FactReview {
        event_updates: vec![EventUpdate {
            id: "actual-1".into(),
            status: EventStatus::Completed,
            changes: vec!["retrieved".into()],
            unresolved: vec![],
            player_dependency: None,
            evidence: vec![citation(2, "retrieved ball")],
        }],
        ..FactReview::default()
    };
    state
        .reconcile(&delta, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
        .unwrap();
    assert_eq!(state.events[0].cause, "found a ball");
    assert_eq!(state.events[0].actors, vec!["a"]);
    assert_eq!(
        state.events[0].evidence,
        vec![citation(1, "ball"), citation(2, "retrieved ball")]
    );
    // Duplicate delivery deduplicates changes and citations, without rewriting provenance.
    state
        .reconcile(&delta, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
        .unwrap();
    assert_eq!(state.events[0].changes, vec!["retrieved"]);
    let before = state.clone();
    delta.event_updates[0].status = EventStatus::Active;
    delta.event_updates[0].unresolved = vec!["again".into()];
    assert!(
        state
            .reconcile(&delta, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
            .is_err()
    );
    assert_eq!(state, before);
    delta.event_updates[0].id = "unknown".into();
    assert!(
        state
            .reconcile(&delta, &committed, &["a".into()], "2026-10-04T10:00:00Z", 3)
            .is_err()
    );
    assert_eq!(state, before);
}

#[test]
fn hook_deltas_preserve_establishment_and_recovery_still_needs_new_proof() {
    let mut state = CreativeState {
        events: vec![event(EventStatus::Completed)],
        ..CreativeState::default()
    };
    let committed = vec![(1, "ball shell".into()), (2, "made a necklace".into())];
    state
        .accept_hooks(
            &hook_candidates(Some(citation(1, "shell"))),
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
    assert_eq!(state.hooks[0].evidence, vec![citation(1, "shell")]);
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
    review.hooks[0].evidence = vec![citation(2, "made a necklace")];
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
fn compact_topology_schema_rejects_removed_analysis_fields() {
    let schema =
        serde_json::to_string(&schemars::schema_for!(nekos::drama_topology::Structure)).unwrap();
    for field in ["roles", "edges", "stimulus", "evidence"] {
        assert!(!schema.contains(field));
    }
    assert!(schema.contains("matter"));
    assert!(!schema.contains("quote"));
    assert!(
        serde_json::from_value::<nekos::drama_topology::Structure>(serde_json::json!({
        "kind":"dyadic","participants":["a","b"],"matter":"original","roles":[]}))
        .is_err()
    );
}

#[test]
fn evidence_accepts_escaped_or_paraphrased_text_but_requires_committed_turn() {
    let committed = vec![(1, "line one\nline two".into())];
    citation(1, "line one\\nline two")
        .validate(&committed)
        .unwrap();
    citation(1, "brief account of both lines")
        .validate(&committed)
        .unwrap();
    assert!(citation(2, "line one").validate(&committed).is_err());
    citation(1, "").validate(&committed).unwrap();
    let mut topology = nekos::drama_topology::State::default();
    topology
        .refresh(
            &[nekos::drama_topology::Turn {
                turn: 1,
                scenes: vec![],
                structures: vec![nekos::drama_topology::Structure {
                    kind: nekos::drama_topology::Kind::Dyadic,
                    participants: vec!["a".into(), "b".into()],
                    initiators: vec!["a".into()],
                    matter: "line one\\nline two".into(),
                    shortest: Some(nekos::drama_topology::Span::FewMinutes),
                    longest: Some(nekos::drama_topology::Span::QuarterHour),
                    duration: None,
                    duration_basis: Some(nekos::drama_topology::DurationBasis::CommonSense),
                    since: None,
                }],
            }],
            &committed,
            &["a".into(), "b".into()],
        )
        .unwrap();
}

#[test]
fn ordinary_counterparts_busy_elsewhere_are_drawn_less_often_and_idle_streams_are_unchanged() {
    let c = catalog();
    let f = c.facets.iter().find(|f| f.id == "shared_play").unwrap();
    let pool = vec![
        eligible("巧克力", true),
        eligible("红豆", true),
        eligible("椰子", true),
    ];
    let idle = std::collections::BTreeMap::new();
    let busy = std::collections::BTreeMap::from([("红豆".to_string(), 150)]);
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for seed in 0..2000 {
        let seed = seed.to_string();
        assert_eq!(
            sample_weighted(f, "巧克力", &pool, "嘉祥", &seed, &idle),
            sample(f, "巧克力", &pool, "嘉祥", &seed)
        );
        let s = sample_weighted(f, "巧克力", &pool, "嘉祥", &seed, &busy);
        if let Some(name) = s.counterpart {
            *counts.entry(name).or_default() += 1;
        }
    }
    assert!(counts["红豆"] > 0);
    assert!(counts["椰子"] > 4 * counts["红豆"]);
}
