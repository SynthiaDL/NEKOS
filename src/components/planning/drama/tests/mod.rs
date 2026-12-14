#[test]
fn catalog_accepts_optional_boundaries_and_omits_absent_ones() {
    let catalog = crate::planning_test_support::drama_config();
    let facets = catalog.facets();
    let actors = facets
        .iter()
        .flat_map(|f| f.characters.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let (mut config, _, _) = fixture();
    *config.facets_mut() = facets.clone();
    config.clone().check(&actors).unwrap();
    let absent = config
        .facets()
        .iter()
        .find(|f| f.boundary.is_none())
        .unwrap();
    let serialized = serde_json::to_value(absent).unwrap();
    assert!(serialized.get("boundary").is_none());
    assert!(serialized.get("source").is_none());
    assert!(config.facets().iter().any(|f| f.boundary.is_some()));
    config.facets_mut()[0].boundary = Some("  ".into());
    assert!(config.clone().check(&actors).is_err());
}

use super::*;

#[test]
fn eligibility_is_checked_even_when_cooldown_prevents_casting() {
    let (config, assessment, actors) = intervention_fixture();
    let mut cases = Vec::new();
    let mut missing = assessment.clone();
    missing.eligibility.pop();
    cases.push(missing);
    let mut duplicate = assessment.clone();
    duplicate.eligibility.push(duplicate.eligibility[0].clone());
    cases.push(duplicate);
    let mut exclusion = assessment;
    exclusion.eligibility[0].exclusions.push("unknown".into());
    cases.push(exclusion);
    for invalid in cases {
        let mut state = DramaState {
            cooldown_remaining: 100,
            ..Default::default()
        };
        let before = state.clone();
        assert!(advance_intervention(&mut state, &config, &invalid, &actors, 3, 0.0).is_err());
        assert_eq!(state, before);
    }
}

#[test]
fn v10_appearance_evidence_is_committed_atomic_and_idempotent() {
    let (mut c, _, _) = intervention_fixture();
    c.intervention_mut().diversity = DiversityConfig {
        appearance_window: 1,
        appearance_penalty: 2,
    };
    let c = c.check(&["a".into(), "b".into(), "c".into()]).unwrap();
    let mut s = DramaState::default();
    let committed = vec![(1, "first final"), (2, "second final")];
    let mut batches = vec![
        AppearanceBatch {
            turn: 1,
            facets: vec![Appearance {
                actor: "a".into(),
                facet_id: "f0".into(),
            }],
        },
        AppearanceBatch {
            turn: 2,
            facets: vec![Appearance {
                actor: "b".into(),
                facet_id: "unknown".into(),
            }],
        },
    ];
    assert!(
        s.prepare_appearances(&c, &batches, &committed, "player")
            .is_err()
    );
    assert_eq!(s.appearances_through_turn, 0);
    assert!(s.appearances.is_empty());
    batches[1].facets[0].facet_id = "f1".into();
    let (appearances, through) = s
        .prepare_appearances(&c, &batches, &committed, "player")
        .unwrap();
    s.appearances = appearances;
    s.appearances_through_turn = through;
    assert_eq!(s.appearances_through_turn, 2);
    assert_eq!(s.appearances.len(), 1);
    let (unchanged, through) = s
        .prepare_appearances(&c, &[], &committed, "player")
        .unwrap();
    assert_eq!(unchanged, s.appearances);
    assert_eq!(through, s.appearances_through_turn);
    assert!(
        s.prepare_appearances(&c, &batches, &committed, "player")
            .is_err()
    );
}

#[test]
fn only_actual_prose_appearances_reduce_facet_weights() {
    let (mut c, a, actors) = intervention_fixture();
    // Make f1 exclusive to "a" and f2 exclusive to "b" while f0 remains shared across all actors.
    c.facets_mut()[1].characters = vec!["a".into()];
    c.facets_mut()[2].characters = vec!["b".into()];
    let c = c.check(&actors).unwrap();
    let candidates = a
        .eligibility
        .iter()
        .map(Candidate::from_projection)
        .collect::<Vec<_>>();
    let mut state = DramaState::default();
    assert_eq!(state.diversity_weights(&c, &candidates)["a"]["f0"], 1000);
    assert_eq!(state.diversity_weights(&c, &candidates)["b"]["f0"], 1000);
    state.appearances.push(AppearanceBatch {
        turn: 1,
        facets: vec![
            Appearance {
                actor: "a".into(),
                facet_id: "f0".into(),
            },
            Appearance {
                actor: "c".into(),
                facet_id: "f0".into(),
            },
            Appearance {
                actor: "a".into(),
                facet_id: "f1".into(),
            },
        ],
    });
    // Shared f0 decays across all actors once per turn even when multiple actors express it.
    assert_eq!(state.diversity_weights(&c, &candidates)["a"]["f0"], 333);
    assert_eq!(state.diversity_weights(&c, &candidates)["b"]["f0"], 333);
    // Exclusive facets remain scoped to their own character.
    assert_eq!(state.diversity_weights(&c, &candidates)["a"]["f1"], 333);
    assert_eq!(state.diversity_weights(&c, &candidates)["b"]["f2"], 1000);

    state.appearances.push(AppearanceBatch {
        turn: 2,
        facets: vec![Appearance {
            actor: "c".into(),
            facet_id: "f0".into(),
        }],
    });
    // Another turn with a different actor further decays shared f0 for every actor.
    assert_eq!(state.diversity_weights(&c, &candidates)["a"]["f0"], 200);
    assert_eq!(state.diversity_weights(&c, &candidates)["b"]["f0"], 200);
}

pub(super) fn intervention_fixture() -> (DramaConfig, InterventionAssessment, Vec<String>) {
    let (mut c, a, actors) = fixture();
    *c.probability_divisor_mut() = 12.0;
    *c.turn_pressure_mut() = 1.0;
    (
        c,
        InterventionAssessment {
            facts: crate::components::planning::drama::events::FactReview::default(),
            activity_turns: vec![],
            pending_requests: vec![],
            reviews: vec![],
            eligibility: a.eligibility,
        },
        actors,
    )
}

#[test]
fn strongly_coupled_draws_use_subset_single_beats_and_allow_empty_pool() {
    let (mut config, assessment, actors) = intervention_fixture();
    *config.turn_pressure_mut() = 100.0;
    config.intervention_mut().activity_coupling.enabled = true;
    config
        .intervention_mut()
        .activity_coupling
        .strong_coupling_allowed_facets = vec!["f0".into()];
    config.facets_mut()[0].profiles = test_profiles();
    let gate = ActivityCoupling {
        current_step: "共同操作".into(),
        strong_coupling: true,
    };
    let mut state = DramaState {
        activity_coupling: Some(gate.clone()),
        ..Default::default()
    };
    advance_intervention(&mut state, &config, &assessment, &actors, 4, 0.0).unwrap();
    assert!(!state.directions.is_empty());
    assert!(
        state
            .directions()
            .flat_map(|d| &d.core.selections)
            .all(|s| s.facet.id == "f0"
                && s.realization.scale
                    == crate::components::planning::drama::realization::Scale::SingleBeat)
    );
    let weak = DramaState::default().draw_pool(
        &config.clone().check(&actors).unwrap(),
        &assessment
            .eligibility
            .iter()
            .map(Candidate::from_projection)
            .collect::<Vec<_>>(),
        "player",
    );
    assert!(weak.values().flatten().any(|f| f.id != "f0"));
    assert!(weak.values().flatten().any(|f| {
        f.profiles
            .iter()
            .any(|p| p.scale == crate::components::planning::drama::realization::Scale::MultiBeat)
    }));
    config
        .intervention_mut()
        .activity_coupling
        .strong_coupling_allowed_facets
        .clear();
    let mut empty = DramaState {
        activity_coupling: Some(gate),
        ..Default::default()
    };
    advance_intervention(&mut empty, &config, &assessment, &actors, 4, 0.0).unwrap();
    assert!(empty.directions.is_empty());
    assert!(empty.directions.is_empty());
    assert!(empty.pressure > 0.0);
}

fn review_intervention(s: &DramaState, a: &mut InterventionAssessment) {
    a.reviews = s
        .directions()
        .map(|d| Review {
            direction_id: d.core.id.clone(),
            status: ReviewStatus::Pending,
            evidence: d
                .core
                .selections
                .iter()
                .map(|s| Evidence {
                    actor: s.actor.clone(),
                    facet_id: s.facet.id.clone(),
                    realized: false,
                    turn: None,
                })
                .collect(),
        })
        .collect();
}

fn advance_intervention(
    s: &mut DramaState,
    c: &DramaConfig,
    a: &InterventionAssessment,
    actors: &[String],
    turn: usize,
    minutes: f64,
) -> crate::Result<()> {
    let config = c.clone().check(actors)?;
    {
        crate::planning_test_support::advance(
            s,
            a,
            crate::planning_test_support::Boundary {
                config: &config,
                player: "player",
                seed_material: &format!("seed-{turn}"),
                turn,
                at: "2026-09-06T08:00:00+09:00",
                minutes,
            },
        )
        .map(|next| *s = next)
    }
}

use crate::planning_test_support::drama_writer_contracts;

fn test_direction(config: &DramaConfig, actor: &str, id: &str) -> Direction {
    Direction {
        core: DirectionCore {
            id: id.into(),
            created_turn: 1,
            created_at: "2026-09-06T08:00:00+09:00".into(),
            status: Status::Pending,
            selections: vec![Selection {
                characterization: None,
                stays_in: None,
                actor: actor.into(),
                facet: (&config.facets()[0]).into(),
                realization: crate::components::planning::drama::realization::Realization {
                    scale: crate::components::planning::drama::realization::Scale::MultiBeat,
                    relationship:
                        crate::components::planning::drama::realization::Relationship::Solo,
                },
            }],
            evidence: vec![],
            reason: "test".into(),
        },

        opening: None,
    }
}

#[test]
fn interrupted_review_releases_emphasis_without_closing_its_event() {
    let (config, mut assessment, actors) = intervention_fixture();
    let mut direction = test_direction(&config, "a", "playing");
    direction.core.status = Status::Active;
    let mut state = DramaState {
        directions: vec![direction],
        ..Default::default()
    };
    review_intervention(&state, &mut assessment);
    assessment.reviews[0].status = ReviewStatus::Interrupted;
    state.cooldown_remaining = 1;
    advance_intervention(&mut state, &config, &assessment, &actors, 2, 0.0).unwrap();
    assert!(state.directions.is_empty());
    assert_eq!(state.ended[0].exit, ExitKind::Interrupted);
    let contracts = drama_writer_contracts();
    let brief = serde_json::to_value(state.writer_projection(2, &contracts)).unwrap();
    assert!(brief.get("actual_events").is_none());
    assert!(brief.get("paused_events").is_none());
}

#[test]
fn writer_gets_pending_opening_but_not_consumed_opening_or_duplicate_progress() {
    let (config, _, _) = intervention_fixture();
    let mut direction = test_direction(&config, "a", "game");
    direction.opening = Some(crate::components::planning::drama::events::ComedyOpening {
        mode: crate::components::planning::drama::events::ComedyBeatMode::Closing,
        buildup: "pick up rope".into(),
        punch: "this is a tactical rope".into(),
        aftershock: Some("b points out the obvious".into()),
        actors: vec!["a".into()],
        selection_actors: vec!["a".into()],
        unresolved: None,
        gag_premise: None,
    });
    let mut state = DramaState {
        directions: vec![direction],
        ..Default::default()
    };
    let contracts = drama_writer_contracts();
    let pending_brief = serde_json::to_value(state.writer_projection(2, &contracts)).unwrap();
    assert!(pending_brief["directions_by_actor"][0].get("opening").is_none());
    assert_eq!(pending_brief["direction_openings"][0]["buildup"], "pick up rope");
    state.directions[0].core.status = Status::Active;
    let brief = serde_json::to_value(state.writer_projection(2, &contracts)).unwrap();
    assert!(brief.get("direction_openings").is_none());
    assert!(
        brief["directions_by_actor"][0]
            .get("established_interaction")
            .is_none()
    );
    // Projection never mutates stored provenance or the designer's opening.
    assert!(state.directions[0].opening.is_some());
}

#[test]
fn failed_pressure_application_does_not_consume_evidence() {
    let (mut config, assessment, actors) = intervention_fixture();
    *config.turn_pressure_mut() = f64::MAX;
    let mut state = DramaState {
        pressure: f64::MAX,
        ..Default::default()
    };
    let before = state.clone();
    assert!(advance_intervention(&mut state, &config, &assessment, &actors, 4, 0.0).is_err());
    assert_eq!(state, before);
}

#[test]
fn ordinary_cast_uses_equal_actor_weights() {
    let (mut c, a, actors) = intervention_fixture();
    *c.turn_pressure_mut() = 12.0;
    *c.cast_size_weights_mut() = CastSizeWeights {
        single: 1,
        pair: 0,
        trio: 0,
    };
    let mut drawn = BTreeSet::new();
    for seed in 0..100 {
        let mut state = DramaState::default();
        {
            crate::planning_test_support::advance(
                &state,
                &a,
                crate::planning_test_support::Boundary {
                    config: &(c).clone().check(&actors).unwrap(),
                    player: "player",
                    seed_material: &seed.to_string(),
                    turn: 4,
                    at: "2026-09-06T08:00:00+09:00",
                    minutes: 0.0,
                },
            )
            .map(|next| state = next)
        }
        .unwrap();
        drawn.insert(state.directions[0].core.selections[0].actor.clone());
        let trace = state.last_trace.unwrap();
        assert_eq!(
            trace["casting"]["draws"][0]["actors"],
            serde_json::json!(["a", "b", "c"])
        );
        assert_eq!(
            trace["casting"]["draws"][0]["actor_weights"],
            serde_json::json!([1000, 1000, 1000])
        );
        assert_eq!(trace["counterpart_selection"]["mode"], "uniform");
        assert_eq!(trace["counterpart_weights"].as_array().unwrap().len(), 1);
        let weights = &trace["counterpart_weights"][0];
        assert_eq!(weights["bias_applied"], false);
        assert_eq!(
            weights["targets"].as_array().unwrap().len(),
            weights["weight_sources"].as_array().unwrap().len()
        );
        assert_eq!(
            weights["base_weights"].as_array().unwrap().len(),
            weights["weights"].as_array().unwrap().len()
        );
    }
    assert_eq!(drawn, actors.iter().cloned().collect());
}

#[test]
fn pressure_uses_only_base_and_capped_time_and_skips_cooldown() {
    let (config, mut assessment, actors) = intervention_fixture();
    for actor in &mut assessment.eligibility {
        actor.available = false;
    }
    let mut state = DramaState::default();
    advance_intervention(&mut state, &config, &assessment, &actors, 4, 45.0).unwrap();
    assert_eq!(state.pressure, 7.0);
    state.cooldown_remaining = 1;
    advance_intervention(&mut state, &config, &assessment, &actors, 5, 45.0).unwrap();
    assert_eq!(state.pressure, 7.0);
    advance_intervention(&mut state, &config, &assessment, &actors, 6, 5.0).unwrap();
    assert_eq!(state.pressure, 9.0);
    let trace = state.last_trace.unwrap();
    assert!(trace.get("repetition_pressure_increment").is_none());
}

#[test]
fn ordinary_cast_accumulates_base_pressure() {
    let (mut c, a, actors) = intervention_fixture();
    let mut state = DramaState::default();
    // Keep the first roll below the trigger threshold so pressure remains visible.
    *c.probability_divisor_mut() = 1e12;
    advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
    assert_eq!(state.pressure, *c.turn_pressure());
    assert!(state.last_trace.as_ref().unwrap().get("skip").is_none());

    *c.turn_pressure_mut() = 12.0;
    *c.probability_divisor_mut() = 12.0;
    let mut state = DramaState::default();
    advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
    assert!(!state.directions.is_empty());
    assert_eq!(
        state.last_trace.unwrap()["casting"]["draws"][0]["actor_weights"],
        serde_json::json!([1000, 1000, 1000])
    );

    // The first turn also uses the same base actor weights.
    let mut state = DramaState::default();
    advance_intervention(&mut state, &c, &a, &actors, 1, 0.0).unwrap();
    assert!(!state.directions.is_empty());
    assert_eq!(
        state.last_trace.unwrap()["casting"]["draws"][0]["actor_weights"],
        serde_json::json!([1000, 1000, 1000])
    );
}

#[test]
fn organic_active_facet_does_not_exclude_actor_or_block_departure() {
    let (mut c, mut a, actors) = intervention_fixture();
    *c.turn_pressure_mut() = 12.0;
    a.eligibility[0].active_facets.push(ActiveFacet {
        facet_id: "f0".into(),
        evidence: vec![events::Citation { turn: 1 }],
    });
    for entry in &mut a.eligibility[1..] {
        entry.available = false;
    }
    let mut state = DramaState::default();
    advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
    assert_eq!(state.directions[0].core.selections[0].actor, "a");
    assert_eq!(
        state.last_trace.as_ref().unwrap()["draw_departure_permissions"]["a"]["turn_away"],
        true
    );
    assert!(
        serde_json::to_value(
            state.writer_projection(4, &drama_writer_contracts())
        )
        .unwrap()
        .get("protected_actors")
        .is_none()
    );
}

#[test]
fn assign_releases_members_and_their_dependents_without_claiming_completion() {
    let (c, a, actors) = intervention_fixture();
    let checked = c.clone().check(&actors).unwrap();
    let opening = |actor: &str| super::events::ComedyOpening {
        mode: super::events::ComedyBeatMode::Closing,
        buildup: "start".into(),
        punch: "line".into(),
        aftershock: Some("after".into()),
        actors: vec![actor.into()],
        selection_actors: vec![actor.into()],
        unresolved: None,
        gag_premise: None,
    };
    let mut needs_b = test_direction(&c, "a", "needs-b");
    needs_b.core.selections[0].realization.relationship = realization::Relationship::Required {
        relation: realization::Relation::Interaction,
        counterpart: realization::Counterpart::Npc("b".into()),
    };
    let mut state = DramaState {
        directions: vec![needs_b, test_direction(&c, "c", "keeps-c")],
        ..Default::default()
    };
    assert_eq!(state.occupancy("player")["b"], "needs-b");
    state
        .prepare_allocation(
            test_direction(&c, "b", "takes-b"),
            &a.eligibility
                .iter()
                .map(Candidate::from_projection)
                .collect::<Vec<_>>(),
            &checked,
            2,
        )
        .unwrap()
        .install();
    state
        .accept_comedy_opening("takes-b", Some(opening("b")))
        .unwrap();
    let ids: Vec<_> = state
        .directions
        .iter()
        .map(|d| d.core.id.as_str())
        .collect();
    assert_eq!(ids, ["keeps-c", "takes-b"]);
    assert_eq!(state.ended[0].exit, ExitKind::Superseded);
    assert_eq!(state.ended[0].direction.core.status, Status::Pending);
    assert_eq!(state.replaced[0].actor, "b");
    assert_eq!(state.replaced[0].role, "required_counterpart");
    state
        .prepare_allocation(
            test_direction(&c, "c", "takes-c"),
            &a.eligibility
                .iter()
                .map(Candidate::from_projection)
                .collect::<Vec<_>>(),
            &checked,
            3,
        )
        .unwrap()
        .install();
    state
        .accept_comedy_opening("takes-c", Some(opening("c")))
        .unwrap();
    let ids: Vec<_> = state
        .directions
        .iter()
        .map(|d| d.core.id.as_str())
        .collect();
    assert_eq!(ids, ["takes-b", "takes-c"]);
    assert_eq!(state.replaced[1].role, "holder");
    // Nobody belongs to two live directions.
    let mut seen = BTreeSet::new();
    for d in &state.directions {
        for s in &d.core.selections {
            assert!(seen.insert(s.actor.clone()));
        }
    }
}

#[test]
fn direction_capacity_blocks_allocation_and_local_members_do_not_extend_protection() {
    let (mut c, mut a, actors) = intervention_fixture();
    *c.turn_pressure_mut() = 12.0;
    c.intervention_mut().max_direction_actors = 2;
    let mut state = DramaState {
        directions: vec![
            test_direction(&c, "a", "one"),
            test_direction(&c, "b", "two"),
        ],
        ..Default::default()
    };
    review_intervention(&state, &mut a);
    advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
    assert_eq!(
        state
            .directions
            .iter()
            .map(|direction| direction.core.id.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"],
    );
    assert_eq!(state.pressure, 0.0);
    assert_eq!(
        state.last_trace.as_ref().unwrap()["skip"],
        "direction capacity full"
    );
    // A single-beat member in a mixed direction loses its emphasis next beat.
    let mut mixed = test_direction(&c, "a", "mixed");
    mixed.core.selections[0].realization.scale =
        crate::components::planning::drama::realization::Scale::SingleBeat;
    mixed
        .core
        .selections
        .push(test_direction(&c, "b", "other").core.selections.remove(0));
    let mut state = DramaState {
        directions: vec![mixed],
        ..Default::default()
    };
    state.cooldown_remaining = 1;
    review_intervention(&state, &mut a);
    advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
}

#[test]
fn performed_multi_beat_is_archived_without_closing_waiting_event() {
    let (c, mut a, actors) = intervention_fixture();
    let mut state = DramaState::default();
    let mut local = test_direction(&c, "a", "local");
    local.core.selections[0].realization.scale =
        crate::components::planning::drama::realization::Scale::SingleBeat;
    state.directions.push(local);
    state.expire_single_beat(2);
    assert!(state.directions.is_empty());
    assert_eq!(state.ended[0].exit, ExitKind::Superseded);
    state.directions.push(test_direction(&c, "b", "long"));
    review_intervention(&state, &mut a);
    a.reviews[0].status = ReviewStatus::Completed;
    a.reviews[0].evidence[0].realized = true;
    a.reviews[0].evidence[0].turn = Some(1);
    state.cooldown_remaining = 1;
    advance_intervention(&mut state, &c, &a, &actors, 100, 10000.0).unwrap();
    assert!(state.directions.is_empty());
    assert_eq!(state.ended.last().unwrap().exit, ExitKind::Completed);
}

#[test]
fn invalid_active_facets_are_atomic() {
    let (c, mut a, actors) = intervention_fixture();
    let mut state = DramaState::default();
    a.eligibility[0].active_facets.push(ActiveFacet {
        facet_id: "unknown".into(),
        evidence: vec![],
    });
    assert!(advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).is_err());
    assert_eq!(state, DramaState::default());
}

#[test]
fn hard_impact_rejects_local_profiles_and_cannot_be_bypassed_by_sampling() {
    let (mut c, a, actors) = intervention_fixture();
    c.facets_mut()[0].impact = Impact::MultiBeatOnly;
    assert!(c.clone().check(&actors).is_err());
    assert!(
        crate::components::planning::drama::realization::legal_profiles(
            &c.facets()[0],
            "a",
            &a.eligibility
                .iter()
                .map(Candidate::from_projection)
                .collect::<Vec<_>>(),
            "player"
        )
        .is_empty()
    );
    c.facets_mut()[0].profiles = test_profiles()
        .into_iter()
        .filter(|p| p.scale == crate::components::planning::drama::realization::Scale::MultiBeat)
        .collect();
    c.clone().check(&actors).unwrap();
    for seed in 0..100 {
        assert_eq!(
            crate::components::planning::drama::realization::sample(
                &c.intervention()
                    .counterpart_selection
                    .check(&actors)
                    .unwrap(),
                &c.facets()[0],
                "a",
                &a.eligibility
                    .iter()
                    .map(Candidate::from_projection)
                    .collect::<Vec<_>>(),
                "player",
                &seed.to_string()
            )
            .scale,
            crate::components::planning::drama::realization::Scale::MultiBeat
        );
    }
}

fn fixture_creative_config()
-> crate::components::planning::drama::events::CreativePlanningConfig {
    use crate::components::context::HistoryPolicy;
    use crate::components::planning::drama::events::{
        ComedyEscalationConfig, ComedyStepConfig, CreativePlanningConfig, CreativeTaskConfig,
        EnvironmentConfig, FacetComedyConfig, PayoffConfig, ReactiveComedyConfig, SetupsConfig,
    };
    let history = HistoryPolicy::compact(65000, 8).unwrap();
    let step = ComedyStepConfig {
        history,
        timeout_seconds: 180,
        instructions: "fixture step instructions".into(),
    };
    let task = CreativeTaskConfig {
        candidate_count: 5,
        history,
        timeout_seconds: 180,
        instructions: "fixture creative instructions".into(),
    };
    CreativePlanningConfig {
        comedy_review_enabled: false,
        facet_comedy: FacetComedyConfig {
            enabled: false,
            probability: 0.25,
        },
        comedy: task,
        setups: SetupsConfig {
            candidate_count: 5,
            max_active_hooks: 30,
            max_scheduled_hooks: 40,
        },
        payoff: PayoffConfig {
            candidate_count: 5,
            history,
            timeout_seconds: 180,
            backoff_schedule_turns: vec![3, 6, 12],
            instructions: "fixture creative instructions".into(),
        },
        comedy_review: step.clone(),
        comedy_revision: step,
        reactive_comedy: ReactiveComedyConfig {
            enabled: false,
            probability: 1.0,
            candidate_count: 3,
            history,
            timeout_seconds: 180,
            instructions: "reactive fixture".into(),
        },
        comedy_escalation: ComedyEscalationConfig {
            enabled: false,
            soft_beats: 3,
            hard_max_beats: 5,
            history,
            timeout_seconds: 180,
            instructions: "escalation fixture".into(),
        },
        environment: EnvironmentConfig {
            enabled: false,
            entry_probability: 0.5,
            offbeat_probability: 0.2,
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 10.0,
            probability_divisor: 16.0,
            cooldown_turns: 2,
            dedup_window: 8,
            candidate_count: 4,
            history,
            timeout_seconds: 180,
            instructions: "environment fixture".into(),
            writer_contract: "environment writer contract fixture".into(),
        },
        wish: super::events::WishConfig {
            enabled: false,
            target_pool_size: 2,
            max_dormant_wishes: 4,
            max_dormant_turns: 16,
            max_unperformed_attempts: 2,
            generation_cooldown_turns: 2,
            surface_cooldown_turns: 2,
            dedup_window: 8,
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 10.0,
            probability_divisor: 16.0,
            history,
            timeout_seconds: 180,
            instructions: "wish fixture".into(),
            writer_contracts: Some(super::events::WishWriterContracts {
                act_now: "wish act_now contract fixture".into(),
                mention_ahead: "wish mention_ahead contract fixture".into(),
            }),
            partner_selection: super::WishPartnerSelectionConfig::Uniform {
                include_player: true,
                allow_solo: true,
            },
        },
    }
}

fn test_profiles() -> Vec<realization::Profile> {
    use strum::VariantArray;
    realization::Scale::VARIANTS
        .iter()
        .copied()
        .map(|scale| realization::Profile {
            scale,
            scale_weight: 1,
            relation_weight: 1,
            required: false,
            relation: realization::Relation::Participation,
            target: realization::Target::SceneNpc,
        })
        .collect()
}

fn test_time_config() -> time::ActivityTimeConfig {
    use activity::Span;
    use strum::VariantArray;
    let (shortest_minutes, longest_minutes) = Span::VARIANTS
        .iter()
        .map(|&span| {
            let (shortest, longest) = match span {
                Span::FewMinutes => (2.0, 5.0),
                Span::QuarterHour => (10.0, 20.0),
                Span::HalfHour => (20.0, 40.0),
                Span::Hour => (45.0, 90.0),
                Span::Hours => (120.0, 300.0),
            };
            ((span, shortest), (span, longest))
        })
        .unzip();
    time::ActivityTimeConfig::new(150, 1.0, 0.5, shortest_minutes, longest_minutes).unwrap()
}

fn fixture() -> (DramaConfig, InterventionAssessment, Vec<String>) {
    let actors: Vec<String> = ["a", "b", "c"].into_iter().map(String::from).collect();
    let config = DramaConfig::new(
        crate::components::planning::characterization::Config {
            enabled: false,
            characterization_preference_probability: 0.65,
            candidates: vec![],
        },
        fixture_creative_config(),
        InterventionConfig {
            counterpart_selection: CounterpartSelectionConfig::Uniform {},
            activity_coupling: ActivityCouplingConfig {
                enabled: false,
                history: crate::components::context::HistoryPolicy::compact(22000, 8).unwrap(),
                instructions: "fixture coupling instructions".into(),
                strong_coupling_allowed_facets: vec![],
            },
            diversity: DiversityConfig {
                appearance_window: 8,
                appearance_penalty: 2,
            },
            cooldown_turns: 2,
            activity_time: test_time_config(),
            max_direction_actors: 4,
            sampling_seed: None,
        },
        true,
        (0..3)
            .map(|n| Facet {
                id: format!("f{n}"),
                characters: actors.clone(),
                description: "a desire".into(),
                boundary: Some("facts first".into()),
                impact: Impact::SingleOrMultiBeat,
                comedy_eligible: true,
                wish_eligible: true,
                profiles: test_profiles().into_iter().take(1).collect(),
            })
            .collect(),
        1.0,
        30.0,
        5.0,
        10.0,
        CastSizeWeights {
            single: 1,
            pair: 2,
            trio: 1,
        },
        drama_writer_contracts(),
    );
    let assessment = InterventionAssessment {
        facts: crate::components::planning::drama::events::FactReview::default(),
        activity_turns: vec![],
        pending_requests: vec![],
        reviews: vec![],
        eligibility: actors
            .iter()
            .map(|a| Eligibility {
                actor: a.clone(),
                available: true,
                exclusions: vec![],
                active_facets: vec![],
                present: false,
            })
            .collect(),
    };
    (config, assessment, actors)
}
#[test]
fn review_deltas_preserve_old_realization_and_merge_without_duplicates() {
    let (config, _, _) = intervention_fixture();
    let mut direction = test_direction(&config, "a", "delta").core;
    let mut review = Review {
        direction_id: "delta".into(),
        status: ReviewStatus::Completed,
        evidence: vec![Evidence {
            actor: "a".into(),
            facet_id: "f0".into(),
            realized: true,
            turn: Some(1),
        }],
    };
    DirectionReview::new(review.clone())
        .check(&direction, 2)
        .map(|review| review.apply(&mut direction))
        .unwrap();
    review.evidence.clear();
    review.status = ReviewStatus::Completed;
    DirectionReview::new(review.clone())
        .check(&direction, 3)
        .map(|review| review.apply(&mut direction))
        .unwrap();
    assert_eq!(direction.evidence.len(), 1);
    assert!(direction.evidence[0].realized);
    review.evidence = vec![Evidence {
        actor: "a".into(),
        facet_id: "f0".into(),
        realized: true,
        turn: Some(3),
    }];
    DirectionReview::new(review.clone())
        .check(&direction, 4)
        .map(|review| review.apply(&mut direction))
        .unwrap();
    DirectionReview::new(review.clone())
        .check(&direction, 4)
        .map(|review| review.apply(&mut direction))
        .unwrap();
    assert_eq!(direction.evidence.len(), 2);
    review.evidence.clear();
    review.status = ReviewStatus::Completed;
    DirectionReview::new(review.clone())
        .check(&direction, 4)
        .map(|review| review.apply(&mut direction))
        .unwrap();
    assert_eq!(direction.evidence[0].turn, Some(1));
}

#[test]
fn completed_review_accepts_performed_facet_without_claiming_required_participation() {
    let (config, _, _) = intervention_fixture();
    let mut direction = test_direction(&config, "a", "completed").core;
    let mut review: Review = serde_json::from_value(serde_json::json!({
        "direction_id": "completed", "status": "completed", "evidence": []
    }))
    .unwrap();
    assert!(
        DirectionReview::new(review.clone())
            .check(&direction, 2)
            .map(|review| review.apply(&mut direction))
            .is_err()
    );
    review.evidence.push(Evidence {
        actor: "a".into(),
        facet_id: "f0".into(),
        realized: false,
        turn: Some(1),
    });
    let original = direction.clone();
    review.evidence[0].turn = Some(2);
    assert!(
        DirectionReview::new(review.clone())
            .check(&direction, 2)
            .map(|review| review.apply(&mut direction))
            .is_err()
    );
    assert_eq!(direction, original);
    review.evidence[0].turn = Some(1);
    DirectionReview::new(review.clone())
        .check(&direction, 2)
        .map(|review| review.apply(&mut direction))
        .unwrap();
    assert_eq!(direction.status, Status::Completed);
}

#[test]
fn current_review_wire_rejects_historical_activity_states() {
    for status in ["active", "waiting", "paused"] {
        assert!(
            serde_json::from_value::<Review>(serde_json::json!({
                "direction_id": "proposal", "status": status, "evidence": []
            }))
            .is_err()
        );
    }
}

#[test]
fn partial_handoff_releases_capacity_and_retains_unfulfilled_required_selection() {
    let (config, _, actors) = intervention_fixture();
    let mut direction = test_direction(&config, "a", "partial");
    direction.core.selections[0].realization.relationship =
        realization::Relationship::Required {
            relation: realization::Relation::Interaction,
            counterpart: realization::Counterpart::Player("player".into()),
        };
    let mut state = DramaState {
        directions: vec![direction],
        ..Default::default()
    };
    let evidence = Evidence {
        actor: "a".into(),
        facet_id: "f0".into(),
        realized: false,
        turn: Some(1),
    };
    let review = DirectionReview::new(Review {
        direction_id: "partial".into(),
        status: ReviewStatus::Completed,
        evidence: vec![evidence.clone()],
    })
    .check(&state.directions[0].core, 2)
    .unwrap();
    state.apply_reviews(vec![review], 2);
    assert!(state.directions.is_empty());
    assert!(state.occupancy("player").is_empty());
    assert_eq!(state.ended[0].direction.core.evidence, vec![evidence]);
    assert!(
        state.ended[0].direction.core.selections[0]
            .realization
            .required()
    );
    let checked = config.check(&actors).unwrap();
    assert_eq!(
        state.allocation_budget(&checked).remaining(),
        checked.intervention().max_direction_actors
    );
    assert!(
        serde_json::to_value(
            state.writer_projection(2, &drama_writer_contracts())
        )
        .unwrap()
        .get("directions_by_actor")
        .is_none()
    );
}

#[test]
fn cumulative_reviews_preserve_committed_realization_and_reject_duplicate_evidence() {
    let (mut config, mut assessment, actors) = intervention_fixture();
    *config.turn_pressure_mut() = 12.0;
    *config.cast_size_weights_mut() = CastSizeWeights {
        single: 1,
        pair: 0,
        trio: 0,
    };
    let mut state = DramaState::default();
    state
        .directions
        .push(test_direction(&config, "a", "cumulative"));
    review_intervention(&state, &mut assessment);
    let mut duplicate = assessment.clone();
    let evidence = duplicate.reviews[0].evidence[0].clone();
    duplicate.reviews[0].evidence.push(evidence);
    let original = state.clone();
    assert!(advance_intervention(&mut state, &config, &duplicate, &actors, 2, 0.0).is_err());
    assert_eq!(state, original);
    let mut unperformed = assessment.clone();
    unperformed.reviews[0].status = ReviewStatus::Completed;
    assert!(advance_intervention(&mut state, &config, &unperformed, &actors, 2, 0.0).is_err());
    assessment.reviews[0].status = ReviewStatus::Completed;
    assessment.reviews[0].evidence[0].realized = true;
    assessment.reviews[0].evidence[0].turn = Some(1);
    advance_intervention(&mut state, &config, &assessment, &actors, 2, 0.0).unwrap();
    assert!(
        state
            .ended
            .iter()
            .any(|d| d.direction.core.id == "cumulative")
    );
    let original = state.clone();
    assert!(advance_intervention(&mut state, &config, &assessment, &actors, 3, 0.0).is_err());
    assert_eq!(state, original);
}

#[test]
fn selection_direction_and_hook_predicates_distinguish_roles_and_states() {
    let (config, _, _) = intervention_fixture();
    let mut direction = test_direction(&config, "a", "predicates");
    direction.opening = Some(events::ComedyOpening {
        mode: events::ComedyBeatMode::Closing,
        buildup: "begin".into(),
        punch: "line".into(),
        aftershock: Some("after".into()),
        actors: vec!["a".into()],
        selection_actors: vec!["a".into()],
        unresolved: None,
        gag_premise: None,
    });
    assert!(direction.pending_opening().is_some());
    direction.core.status = Status::Active;
    assert!(direction.pending_opening().is_none());

    let mut selection = direction.core.selections[0].clone();
    selection.realization.relationship = realization::Relationship::Solo;
    assert_eq!(selection.counterpart(), None);
    assert_eq!(selection.required_counterpart(), None);

    selection.realization.relationship = realization::Relationship::Optional {
        relation: realization::Relation::Participation,
        counterpart: realization::Counterpart::Npc("b".into()),
    };
    assert_eq!(selection.counterpart(), Some("b"));
    assert_eq!(selection.required_counterpart(), None);

    selection.realization.relationship = realization::Relationship::Required {
        relation: realization::Relation::Interaction,
        counterpart: realization::Counterpart::Npc("b".into()),
    };
    assert_eq!(selection.counterpart(), Some("b"));
    assert_eq!(selection.required_counterpart(), Some("b"));

    let unrealized = Evidence {
        actor: selection.actor.clone(),
        facet_id: selection.facet.id.clone(),
        realized: false,
        turn: None,
    };
    assert!(selection.matches_evidence(&unrealized));
    assert!(!selection.is_realized_by(&unrealized));
    direction.core.evidence.push(unrealized);
    assert!(!direction.core.is_realized(&selection));

    let realized = Evidence {
        actor: selection.actor.clone(),
        facet_id: selection.facet.id.clone(),
        realized: true,
        turn: Some(1),
    };
    assert!(selection.is_realized_by(&realized));
    direction.core.evidence.push(realized);
    assert!(direction.core.is_realized(&selection));

    assert!(events::HookStatus::Established.is_open());
    assert!(events::HookStatus::Ready.is_open());
    assert!(!events::HookStatus::Recovered.is_open());
    assert!(!events::HookStatus::Invalidated.is_open());
}

#[test]
fn facet_catalog_declares_comedy_eligibility_and_rejects_missing_field() {
    let raw = include_str!("../../../../../tests/fixtures/config/prompts/drama-facets.json");
    let facets: Vec<Facet> = serde_json::from_str(raw).unwrap();
    assert!(!facets.is_empty());
    assert!(facets.iter().any(|f| f.comedy_eligible));
    assert!(facets.iter().any(|f| !f.comedy_eligible));

    let mut missing: serde_json::Value = serde_json::from_str(raw).unwrap();
    missing[0]
        .as_object_mut()
        .unwrap()
        .remove("comedy_eligible")
        .unwrap();
    let error = serde_json::from_value::<Vec<Facet>>(missing).unwrap_err();
    assert!(error.to_string().contains("comedy_eligible"));
}

#[test]
fn pre_install_comedy_unlocks_general_counterparts_without_evicting_bystanders() {
    use crate::components::planning::drama::realization::{
        Profile, Relation, Relationship, Scale, Target,
    };
    const NOW: &str = "2026-10-01T12:00:00Z";
    let (mut config, mut assessment, actors) = intervention_fixture();
    config.event_designer_mut().facet_comedy.enabled = true;
    config.event_designer_mut().facet_comedy.probability = 1.0;
    *config.cast_size_weights_mut() = crate::components::planning::CastSizeWeights {
        single: 1,
        pair: 0,
        trio: 0,
    };
    *config.facets_mut() = vec![Facet {
        id: "f0".into(),
        characters: vec!["a".into()],
        description: "general".into(),
        boundary: None,
        impact: Impact::SingleOrMultiBeat,
        comedy_eligible: true,
        wish_eligible: false,
        profiles: vec![Profile {
            scale: Scale::SingleBeat,
            scale_weight: 1,
            relation_weight: 1,
            required: true,
            relation: Relation::Interaction,
            target: Target::SceneParticipant,
        }],
    }];
    let mut bystander_dir = test_direction(&config, "b", "bystander-live");
    let checked = config.check(&actors).unwrap();
    bystander_dir.core.selections[0].realization.relationship = Relationship::Solo;
    let mut state = DramaState {
        pressure: 100.0,
        directions: vec![bystander_dir],
        ..Default::default()
    };
    // Only a can initiate; b is present as a bystander with a live direction.
    assessment.eligibility[1].available = false;
    assessment.eligibility[2].present = false;
    assessment.eligibility[2].available = false;
    let candidates: Vec<_> = assessment
        .eligibility
        .iter()
        .map(|e| Candidate::at_boundary(e, true))
        .collect();
    let ctx = DramaAdvanceContext {
        writer_policy: crate::components::planning::config::WriterPolicy {
            character_probability: 1.0,
            plot_probability: 1.0,
            motive_probability: 1.0,
        },
        checked_motive: None,
        config: &checked,
        committed_foreground: &actors,
        player: "player",
        seed: "unlock-seed",
        turn: 2,
        at: NOW,
        minutes: 5.0,
    };
    let mut trace = DramaTrace::new(&ctx, &assessment, &state);
    let leave = state.draw_departure_permissions(&ctx, &assessment, &candidates);
    let comedy = state
        .draw_ordinary(&ctx, &candidates, &leave, &mut trace, 1.0, true)
        .unwrap()
        .unwrap();
    assert!(comedy.includes_actor_facet("a", "f0"));
    assert_eq!(state.directions.len(), 2);
    let new_dir = state
        .directions
        .iter()
        .find(|d| d.core.created_turn == 2)
        .unwrap();
    assert_eq!(
        new_dir.core.selections[0].realization.relationship,
        Relationship::Solo
    );
    assert!(state.replaced.is_empty());
    assert!(state.ended.is_empty());
}

#[test]
fn pending_ordinary_draw_comedy_unlocks_npc_and_keeps_player() {
    use crate::components::planning::drama::realization::{
        Counterpart, Profile, Relation, Relationship, Scale, Target,
    };
    const NOW: &str = "2026-10-01T12:00:00Z";
    let (mut config, assessment, actors) = intervention_fixture();
    config.event_designer_mut().facet_comedy.enabled = true;
    config.event_designer_mut().facet_comedy.probability = 1.0;
    *config.facets_mut() = vec![Facet {
        id: "f0".into(),
        characters: vec!["a".into()],
        description: "general".into(),
        boundary: None,
        impact: Impact::SingleOrMultiBeat,
        comedy_eligible: true,
        wish_eligible: false,
        profiles: vec![Profile {
            scale: Scale::SingleBeat,
            scale_weight: 1,
            relation_weight: 1,
            required: true,
            relation: Relation::Interaction,
            target: Target::SceneParticipant,
        }],
    }];
    let checked = config.check(&actors).unwrap();
    let candidates: Vec<_> = assessment
        .eligibility
        .iter()
        .map(|e| Candidate::at_boundary(e, true))
        .collect();
    let mut delayed_state = DramaState {
        pending_ordinary_draw: Some(PendingOrdinaryDraw {
            seed: "delayed-seed".into(),
            turn: 3,
            at: NOW.into(),
            allow_comedy: true,
            slots: vec![
                PendingOrdinarySlot {
                    actor: "a".into(),
                    facet: SelectedFacet::from(&checked.facets()[0]),
                    comedy_eligible: true,
                    realization: realization::PreparedSlot {
                        scale: Scale::SingleBeat,
                        required: true,
                        relation: Relation::Interaction,
                        target: Target::SceneNpc,
                        options: vec![Some(Counterpart::Npc("b".into()))],
                        weights: vec![1],
                    },
                    stays_in: Some("喝茶".into()),
                },
                PendingOrdinarySlot {
                    actor: "c".into(),
                    facet: SelectedFacet::from(&checked.facets()[0]),
                    comedy_eligible: true,
                    realization: realization::PreparedSlot {
                        scale: Scale::SingleBeat,
                        required: true,
                        relation: Relation::Interaction,
                        target: Target::Player,
                        options: vec![Some(Counterpart::Player("player".into()))],
                        weights: vec![1],
                    },
                    stays_in: None,
                },
            ],
            eligibility: candidates.iter().map(Candidate::projection).collect(),
        }),
        ..Default::default()
    };
    let (dir_id, delayed_comedy) = delayed_state
        .resolve_pending_ordinary_draw(&checked, &[])
        .unwrap();
    assert!(delayed_comedy.unwrap().includes_actor_facet("a", "f0"));
    let delayed_dir = delayed_state
        .directions
        .iter()
        .find(|d| d.core.id == dir_id)
        .unwrap();
    assert_eq!(
        delayed_dir.core.selections[0].realization.relationship,
        Relationship::Solo
    );
    assert_eq!(
        delayed_dir.core.selections[0].stays_in.as_deref(),
        Some("喝茶")
    );
    assert_eq!(
        delayed_dir.core.selections[1]
            .realization
            .required_counterpart(),
        Some("player")
    );
}

#[test]
fn reactive_comedy_preserves_gate_skips_and_seeded_draw() {
    use crate::components::planning::drama::events::{TurnToneCategory, TurnToneVerdict};
    let mut previous_roll = None;
    for probability in [0.0, 1.0] {
        for gate_verdict in [None, Some(false), Some(true)] {
            let (mut cfg, mut assessment, actors) = fixture();
            cfg.event_designer_mut().reactive_comedy.enabled = true;
            cfg.event_designer_mut().reactive_comedy.probability = probability;
            let checked = cfg.check(&actors).unwrap();
            let foreground = ["a".to_owned(), "b".to_owned()];
            assessment.eligibility = actors
                .iter()
                .map(|actor| Eligibility {
                    actor: actor.clone(),
                    available: foreground.contains(actor),
                    exclusions: vec![],
                    active_facets: vec![],
                    present: foreground.contains(actor),
                })
                .collect();
            let gate = TurnToneVerdict {
                interaction_targets: vec![],
                tone_category: if gate_verdict == Some(true) {
                    TurnToneCategory::Riffable
                } else {
                    TurnToneCategory::RoutineNeutral
                },
            };
            // Keep ordinary casting in cooldown so this fixture isolates reactive selection.
            let (state, decision) = crate::planning_test_support::advance_with_turn_tone(
                &DramaState {
                    cooldown_remaining: 1,
                    ..Default::default()
                },
                &assessment,
                crate::planning_test_support::Boundary {
                    config: &checked,
                    player: "player",
                    seed_material: "reactive-seed",
                    turn: 1,
                    at: "2026-09-06T08:00:00+09:00",
                    minutes: 1.0,
                },
                gate_verdict.map(|_| gate),
                |planner| planner.creative_decision().clone(),
            )
            .unwrap();
            let expected_trigger = gate_verdict == Some(true) && probability > 0.0;
            assert_eq!(
                matches!(
                    decision.target,
                    Some(advance::CreativeTarget::ReactiveComedy { .. })
                ),
                expected_trigger
            );
            let trace = state.last_trace.as_ref().unwrap();
            match gate_verdict {
                None => assert!(trace.get("reactive_comedy").is_none()),
                Some(false) => {
                    assert_eq!(trace["reactive_comedy"]["skip"], "turn_tone_blocked");
                    assert!(trace["reactive_comedy"].get("roll").is_none());
                }
                Some(true) => {
                    let reactive = &trace["reactive_comedy"];
                    assert_eq!(reactive["triggered"], expected_trigger);
                    if expected_trigger {
                        assert_eq!(Some(reactive["roll"].clone()), previous_roll);
                        assert!(reactive.get("skip").is_none());
                    } else {
                        previous_roll = Some(reactive["roll"].clone());
                        assert_eq!(reactive["skip"], "probability_roll");
                    }
                }
            }
        }
    }
}

#[test]
fn facet_comedy_respects_turn_tone_and_light_banter_blocks_reactive_comedy() {
    use crate::components::planning::drama::events::{TurnToneCategory, TurnToneVerdict};

    const NOW: &str = "2026-09-06T08:00:00+09:00";
    let (mut cfg, base_assessment, actors) = fixture();
    cfg.event_designer_mut().facet_comedy.enabled = true;
    cfg.event_designer_mut().facet_comedy.probability = 1.0;
    cfg.event_designer_mut().reactive_comedy.enabled = true;
    cfg.event_designer_mut().reactive_comedy.probability = 1.0;
    *cfg.turn_pressure_mut() = 10.0;
    let checked = cfg.check(&actors).unwrap();
    let foreground = vec!["a".to_owned(), "b".to_owned()];
    let candidates: Vec<_> = base_assessment
        .eligibility
        .iter()
        .map(|e| Candidate::at_boundary(e, foreground.contains(&e.actor)))
        .collect();
    let ctx = DramaAdvanceContext {
        writer_policy: crate::components::planning::config::WriterPolicy {
            character_probability: 1.0,
            plot_probability: 1.0,
            motive_probability: 1.0,
        },
        checked_motive: None,
        config: &checked,
        committed_foreground: &foreground,
        player: "player",
        seed: "facet-turn-tone-seed",
        turn: 2,
        at: NOW,
        minutes: 1.0,
    };

    for blocked_tone in [
        TurnToneCategory::RomanticIntimacy,
        TurnToneCategory::QuietComfort,
        TurnToneCategory::SeriousCoordination,
    ] {
        let mut state = DramaState::default();
        let verdict = TurnToneVerdict {
            interaction_targets: vec![],
            tone_category: blocked_tone,
        };
        let decision = state
            .advance_round_state(
                &ctx,
                &base_assessment,
                &foreground,
                &candidates,
                vec![],
                advance::AdvanceGates {
                    turn_tone: Some(&verdict),
                    environment: None,
                    wish: None,
                    wish_seed_trace: None,
                    scene_transition: false,
                },
            )
            .unwrap();
        assert!(
            !state.directions.is_empty(),
            "ordinary direction still casts under {blocked_tone:?}"
        );
        assert!(
            !matches!(decision.target, Some(CreativeTarget::Comedy { .. })),
            "facet comedy must be blocked under {blocked_tone:?}"
        );
    }

    for allowed_tone in [TurnToneCategory::LightBanter, TurnToneCategory::RoutineNeutral] {
        let mut state = DramaState::default();
        let verdict = TurnToneVerdict {
            interaction_targets: vec![],
            tone_category: allowed_tone,
        };
        let decision = state
            .advance_round_state(
                &ctx,
                &base_assessment,
                &foreground,
                &candidates,
                vec![],
                advance::AdvanceGates {
                    turn_tone: Some(&verdict),
                    environment: None,
                    wish: None,
                    wish_seed_trace: None,
                    scene_transition: false,
                },
            )
            .unwrap();
        assert!(
            matches!(decision.target, Some(CreativeTarget::Comedy { .. })),
            "facet comedy should be allowed under {allowed_tone:?}"
        );
        assert_eq!(
            state.last_trace.as_ref().unwrap()["reactive_comedy"]["skip"],
            "turn_tone_blocked"
        );
    }
}

#[test]
fn reactive_comedy_filters_offscreen_interaction_targets_and_scene_transitions() {
    use crate::components::planning::drama::activity::PendingRequest;
    use crate::components::planning::drama::events::{TurnToneCategory, TurnToneVerdict};

    const NOW: &str = "2026-09-06T08:00:00+09:00";
    let (mut cfg, base_assessment, actors) = fixture();
    cfg.event_designer_mut().reactive_comedy.enabled = true;
    cfg.event_designer_mut().reactive_comedy.probability = 1.0;
    let checked = cfg.check(&actors).unwrap();
    let mut riffable = TurnToneVerdict {
        interaction_targets: vec![],
        tone_category: TurnToneCategory::Riffable,
    };
    let committed_foreground = vec!["a".to_owned(), "b".to_owned()];
    let new_foreground = vec!["b".to_owned(), "c".to_owned()];
    let candidates: Vec<_> = base_assessment
        .eligibility
        .iter()
        .map(|e| Candidate::at_boundary(e, new_foreground.contains(&e.actor)))
        .collect();
    let ctx = DramaAdvanceContext {
        writer_policy: crate::components::planning::config::WriterPolicy {
            character_probability: 1.0,
            plot_probability: 1.0,
            motive_probability: 1.0,
        },
        checked_motive: None,
        config: &checked,
        committed_foreground: &committed_foreground,
        player: "player",
        seed: "reactive-filter-seed",
        turn: 2,
        at: NOW,
        minutes: 1.0,
    };

    // 1. Any interaction target outside the settled foreground skips reactive comedy (T338 case).
    riffable.interaction_targets = vec!["a".into(), "b".into()];
    let mut state_left = DramaState {
        cooldown_remaining: 1,
        ..Default::default()
    };
    let decision_left = state_left
        .advance_round_state(
            &ctx,
            &base_assessment,
            &new_foreground,
            &candidates,
            vec![],
            advance::AdvanceGates {
                turn_tone: Some(&riffable),
                environment: None,
                wish: None,
                wish_seed_trace: None,
                scene_transition: true,
            },
        )
        .unwrap();
    assert!(decision_left.target.is_none());
    let trace_left = state_left.last_trace.as_ref().unwrap();
    assert_eq!(
        trace_left["reactive_comedy"]["skip"],
        "interaction_target_offscreen"
    );
    assert!(trace_left["reactive_comedy"].get("roll").is_none());

    // 2. Empty interaction_targets on a scene transition skips stale prior-scene riffable.
    riffable.interaction_targets.clear();
    let mut state_transition = DramaState {
        cooldown_remaining: 1,
        ..Default::default()
    };
    let decision_transition = state_transition
        .advance_round_state(
            &ctx,
            &base_assessment,
            &new_foreground,
            &candidates,
            vec![],
            advance::AdvanceGates {
                turn_tone: Some(&riffable),
                environment: None,
                wish: None,
                wish_seed_trace: None,
                scene_transition: true,
            },
        )
        .unwrap();
    assert!(decision_transition.target.is_none());
    assert_eq!(
        state_transition.last_trace.as_ref().unwrap()["reactive_comedy"]["skip"],
        "scene_transition"
    );

    // 3. All interaction_targets present in new foreground still triggers on a transition
    //    and strips offscreen pending_requests.
    let mut assessment_present = base_assessment.clone();
    riffable.interaction_targets = vec!["b".into()];
    assessment_present.pending_requests = vec![
        PendingRequest {
            from: "a".into(),
            to: "b".into(),
            request: "offscreen sender".into(),
            turn: 1,
        },
        PendingRequest {
            from: "b".into(),
            to: "c".into(),
            request: "in-room request".into(),
            turn: 1,
        },
    ];
    let mut state_present = DramaState {
        cooldown_remaining: 1,
        ..Default::default()
    };
    let decision_present = state_present
        .advance_round_state(
            &ctx,
            &assessment_present,
            &new_foreground,
            &candidates,
            vec![],
            advance::AdvanceGates {
                turn_tone: Some(&riffable),
                environment: None,
                wish: None,
                wish_seed_trace: None,
                scene_transition: true,
            },
        )
        .unwrap();
    match decision_present.target {
        Some(advance::CreativeTarget::ReactiveComedy {
            interaction_targets,
            pending_requests,
        }) => {
            assert_eq!(interaction_targets, vec!["b".to_owned()]);
            assert_eq!(pending_requests.len(), 1);
            assert_eq!(pending_requests[0].from, "b");
            assert_eq!(pending_requests[0].to, "c");
        }
        other => panic!("expected ReactiveComedy target, got {other:?}"),
    }
}

#[test]
fn reactive_comedy_reconciles_background_player_left_and_time_jump_through_session() {
    use crate::components::context::{HistoryPolicy, PrefixScope};
    use crate::components::planning::background::{
        BackgroundAction, BackgroundState, BackgroundUpdate, OffscreenActorState, OffscreenExit,
        OffscreenExitReason, Perceptible,
    };
    use crate::components::planning::config::{
        BackgroundContextConfig, CheckedPlanningConfig, PlannerHistoryConfig, PlanningConfig,
        PlanningConfigData,
    };
    use crate::components::planning::drama::events::{TurnToneCategory, TurnToneVerdict};
    use crate::components::planning::state::PlanningState;
    use crate::components::planning::{
        Background, EventsResult, InteractionResult, PersonaResult, PlanningTask, Recognition,
        RecognitionResult, WorldPlanningSession,
    };
    use std::collections::BTreeMap;

    const T1: &str = "2026-09-06T22:08:00+09:00";
    const T2: &str = "2026-09-07T08:00:00+09:00";
    let (mut cfg, base_assessment, actors) = fixture();
    cfg.event_designer_mut().reactive_comedy.enabled = true;
    cfg.event_designer_mut().reactive_comedy.probability = 1.0;
    let checked = cfg.check(&actors).unwrap();
    let compact = |limit, retain| HistoryPolicy::compact(limit, retain).unwrap();
    let settings = CheckedPlanningConfig::new(
        PlanningConfig::from_data(PlanningConfigData {
            writer_policies: [(
                "fixture-writer".into(),
                crate::components::planning::config::WriterPolicy {
                    character_probability: 1.0,
                    plot_probability: 1.0,
                    motive_probability: 1.0,
                },
            )]
            .into(),
            characters: actors.clone(),
            background: BackgroundContextConfig {
                history: HistoryPolicy::full(),
                prefix_scope: PrefixScope::Private,
                contract: "bg".into(),
            },
            protocol_correction: "corr".into(),
            histories: PlannerHistoryConfig {
                foreground: HistoryPolicy::full(),
                persona: compact(55_000, 8),
                relationships: compact(60_000, 8),
                characterizations: compact(65_000, 8),
                interaction: compact(55_000, 8),
                events: compact(70_000, 8),
                turn_tone: compact(40_000, 4),
                environment_gate: compact(40_000, 8),
                wish_gate: compact(45_000, 6),
            },
            persona_metric_window: 8,
            relationships_opportunity_window: 8,
            characterizations_metric_window: 8,
            relationships: crate::components::planning::relationship::Config {
                enabled: false,
                base_probability: 0.0,
                missed_probability_step: 0.02,
                groups: vec![],
                candidates: vec![],
                writer_contract: String::new(),
            },
            instructions: [
                PlanningTask::Background,
                PlanningTask::Foreground,
                PlanningTask::Persona,
                PlanningTask::Interaction,
                PlanningTask::Events,
                PlanningTask::Characterizations,
                PlanningTask::TurnTone,
                PlanningTask::EnvironmentGate,
                PlanningTask::WishGate,
            ]
            .into_iter()
            .map(|task| (task, "fixture instructions".into()))
            .collect(),
        }),
        Some(checked),
    )
    .unwrap();

    let make_state = || {
        let mut bg = BackgroundState {
            foreground: vec!["a".into(), "b".into()],
            actors: BTreeMap::new(),
        };
        bg.actors.insert(
            "c".into(),
            OffscreenActorState::new("bedroom", "recording", T1),
        );
        PlanningState {
            background: bg,
            drama: Some(DramaState {
                cooldown_remaining: 1,
                appearances_through_turn: 1,
                activities: super::activity::State {
                    recognized_through_turn: 1,
                    turns: vec![],
                },
                ..Default::default()
            }),
            through_time: Some(T1.into()),
            ..Default::default()
        }
    };

    let run_case = |update: BackgroundUpdate, interaction_targets: Vec<String>| {
        let mut planner = WorldPlanningSession::new(
            crate::components::planning::state::StoredPlanningState::new(make_state())
                .check()
                .unwrap(),
            &settings,
            crate::planning_test_support::story_context(
                crate::planning_test_support::StoryFixture {
                    session_id: "transition-fixture",
                    player: "player",
                    current_time: T1,
                    scene_context: "",
                    turns: 1,
                    set_last_turn_id: true,
                    request_prefix: "req",
                    user_input: "hello",
                    narrative: |_| "prior turn".into(),
                },
            ),
            "turn input".into(),
            "transition-seed".into(),
            "fixture-writer",
        )
        .unwrap();
        let bg = planner.check_background(Background::new(update)).unwrap();
        let raw = vec![
            RecognitionResult::Persona(PersonaResult {
                eligibility: base_assessment.eligibility.clone(),
                appearances: vec![],
            }),
            RecognitionResult::Interaction(InteractionResult {
                activity_turns: vec![],
                pending_requests: vec![],
            }),
            RecognitionResult::Events(EventsResult {
                reviews: vec![],
                facts: super::events::FactReview::default(),
            }),
            RecognitionResult::TurnTone(TurnToneVerdict {
                interaction_targets,
                tone_category: TurnToneCategory::Riffable,
            }),
        ];
        let checked = raw
            .into_iter()
            .map(|r| planner.check_recognition(Recognition::new(r), &bg))
            .collect::<crate::Result<Vec<_>>>()
            .unwrap();
        planner
            .prepare_recognitions(bg, checked)
            .unwrap()
            .apply(&mut planner)
            .unwrap();
        (
            planner.state().drama.as_ref().unwrap().clone(),
            planner.creative_decision().clone(),
        )
    };

    let player_left_update = BackgroundUpdate {
        target_time: T1.into(),
        foreground: vec!["b".into(), "c".into()],
        updates: vec![BackgroundAction {
            actor: "a".into(),
            location: "living room".into(),
            action: "watching tv".into(),
        }],
        visible: vec![Perceptible {
            actor: "c".into(),
            observation: "c looks up from the bed".into(),
            perception_basis: "entered bedroom".into(),
        }],
        offscreen_exits: vec![OffscreenExit {
            actor: "a".into(),
            reason: OffscreenExitReason::PlayerLeft,
            basis: "player walked to bedroom with b".into(),
        }],
    };

    // Case A: PlayerLeft with interaction_targets = [a, b] -> skipped by interaction_target_offscreen.
    let (state_a, dec_a) = run_case(player_left_update.clone(), vec!["a".into(), "b".into()]);
    assert!(dec_a.target.is_none());
    assert_eq!(
        state_a.last_trace.as_ref().unwrap()["reactive_comedy"]["skip"],
        "interaction_target_offscreen"
    );

    // Case B: PlayerLeft with empty interaction_targets -> skipped by scene_transition.
    let (state_b, dec_b) = run_case(player_left_update.clone(), vec![]);
    assert!(dec_b.target.is_none());
    assert_eq!(
        state_b.last_trace.as_ref().unwrap()["reactive_comedy"]["skip"],
        "scene_transition"
    );

    // Case C: PlayerLeft with interaction_targets = [b] (present in new foreground) -> triggers.
    let (state_c, dec_c) = run_case(player_left_update, vec!["b".into()]);
    assert!(matches!(
        dec_c.target,
        Some(advance::CreativeTarget::ReactiveComedy { ref interaction_targets, .. })
            if interaction_targets == &vec!["b".to_owned()]
    ));
    assert_eq!(
        state_c.last_trace.as_ref().unwrap()["reactive_comedy"]["triggered"],
        true
    );

    // Case D: Time jump out of an existing scene with empty interaction_targets -> scene_transition.
    let time_jump_update = BackgroundUpdate {
        target_time: T2.into(),
        foreground: vec!["c".into()],
        updates: vec![
            BackgroundAction {
                actor: "a".into(),
                location: "shop".into(),
                action: "opening".into(),
            },
            BackgroundAction {
                actor: "b".into(),
                location: "kitchen".into(),
                action: "prepping".into(),
            },
        ],
        visible: vec![Perceptible {
            actor: "c".into(),
            observation: "c is opening the curtains".into(),
            perception_basis: "next morning in the shop".into(),
        }],
        offscreen_exits: vec![],
    };
    let (state_d, dec_d) = run_case(time_jump_update, vec![]);
    assert!(dec_d.target.is_none());
    assert_eq!(
        state_d.last_trace.as_ref().unwrap()["reactive_comedy"]["skip"],
        "scene_transition"
    );
}

#[test]
fn comedy_escalation_preempts_and_drops_on_departure() {
    use crate::components::planning::drama::events::{
        RunningGag, RunningGagOrigin, RunningGagStatus, TurnToneCategory, TurnToneVerdict,
    };

    let (mut cfg, mut assessment, actors) = fixture();
    cfg.event_designer_mut().reactive_comedy.enabled = true;
    cfg.event_designer_mut().comedy_escalation.enabled = true;
    let checked = cfg.check(&actors).unwrap();
    let foreground = ["a".to_owned(), "b".to_owned()];
    assessment.eligibility = actors
        .iter()
        .map(|actor| Eligibility {
            actor: actor.clone(),
            available: foreground.contains(actor),
            exclusions: vec![],
            active_facets: vec![],
            present: foreground.contains(actor),
        })
        .collect();
    let gate_yes = TurnToneVerdict {
        interaction_targets: vec![],
        tone_category: TurnToneCategory::Riffable,
    };
    // Isolate creative priority from ordinary direction installation.
    let mut esc_state = DramaState {
        cooldown_remaining: 1,
        ..Default::default()
    };
    esc_state.creative.running_gag = Some(RunningGag {
        id: "gag-1".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "tea mixup".into(),
        actors: vec!["a".into()],
        current_beat: 1,
        prior_beats: vec!["beat 1".into()],
        pending_beat_review: false,
        pending_resolution: false,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 1,
    });
    let dropped_state = esc_state.clone();
    let (esc_state, esc_decision) = crate::planning_test_support::advance_with_turn_tone(
        &esc_state,
        &assessment,
        crate::planning_test_support::Boundary {
            config: &checked,
            player: "player",
            seed_material: "esc-seed",
            turn: 2,
            at: "2026-09-06T08:05:00+09:00",
            minutes: 1.0,
        },
        Some(gate_yes),
        |planner| planner.creative_decision().clone(),
    )
    .unwrap();
    assert!(matches!(
        esc_decision.target,
        Some(advance::CreativeTarget::ComedyEscalation { ref gag_id }) if gag_id == "gag-1"
    ));

    assert!(
        esc_state
            .last_trace
            .as_ref()
            .unwrap()
            .get("reactive_comedy")
            .is_none()
    );

    for eligibility in &mut assessment.eligibility {
        eligibility.available = eligibility.actor == "b";
        eligibility.present = eligibility.actor == "b";
    }
    let (dropped_state, dropped_decision) =
        crate::planning_test_support::advance_with_turn_tone(
            &dropped_state,
            &assessment,
            crate::planning_test_support::Boundary {
                config: &checked,
                player: "player",
                seed_material: "drop-seed",
                turn: 2,
                at: "2026-09-06T08:05:00+09:00",
                minutes: 1.0,
            },
            None,
            |planner| planner.creative_decision().clone(),
        )
        .unwrap();
    assert!(dropped_state.creative.running_gag.is_none());
    assert_eq!(dropped_state.creative.ended_running_gags.len(), 1);
    assert_eq!(
        dropped_state.creative.ended_running_gags[0].status,
        RunningGagStatus::Dropped
    );
    assert!(dropped_decision.target.is_none());
}

#[test]
fn reject_proposals_handles_reactive_comedy_and_comedy_escalation() {
    use crate::components::planning::drama::events::{
        ComedyBeatMode, ComedyOpening, RunningGag, RunningGagOrigin, RunningGagStatus,
        SelectedComedyBeat, StandaloneComedyKind,
    };
    use crate::components::planning::proposals::{
        Proposal, ProposalContent, ProposalRejection, RejectionRecord, RejectionScope,
    };

    let opening = ComedyOpening {
        mode: ComedyBeatMode::Volley,
        buildup: "b".into(),
        punch: "p".into(),
        aftershock: Some("a".into()),
        actors: vec!["a".into()],
        selection_actors: vec!["a".into()],
        unresolved: Some("u".into()),
        gag_premise: None,
    };
    let mut rej_state = DramaState::default();
    rej_state.creative.selected_comedy_beat = Some(SelectedComedyBeat {
        id: "beat-r".into(),
        kind: StandaloneComedyKind::Reactive,
        opening: opening.clone(),
    });
    rej_state.creative.pending_reactive_review = true;
    rej_state.reject_proposals(
        &[RejectionRecord {
            turn: 1,
            original: Proposal {
                reference: "reactive_comedy:beat-r".into(),
                content: ProposalContent::ReactiveComedy {
                    beat_id: "beat-r".into(),
                    opening: opening.clone(),
                },
            },
            sources: vec![],
            rejection: ProposalRejection {
                proposal_ref: "reactive_comedy:beat-r".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "wrong tone".into(),
                basis: "observed".into(),
            },
        }],
        &[3, 6, 12],
    );
    assert!(rej_state.creative.selected_comedy_beat.is_none());
    assert!(!rej_state.creative.pending_reactive_review);

    let mut esc_rej_state = DramaState::default();
    esc_rej_state.creative.running_gag = Some(RunningGag {
        id: "gag-1".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "tea mixup".into(),
        actors: vec!["a".into()],
        current_beat: 1,
        prior_beats: vec!["beat 1".into()],
        pending_beat_review: false,
        pending_resolution: false,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 1,
    });
    esc_rej_state.reject_proposals(
        &[RejectionRecord {
            turn: 2,
            original: Proposal {
                reference: "comedy_escalation:gag-1:2".into(),
                content: ProposalContent::ComedyEscalation {
                    gag_id: "gag-1".into(),
                    opening,
                },
            },
            sources: vec![],
            rejection: ProposalRejection {
                proposal_ref: "comedy_escalation:gag-1:2".into(),
                scope: RejectionScope::FuturePlan {
                    impact: "drop running gag".into(),
                },
                faulty_premise: "premise invalid".into(),
                basis: "observed".into(),
            },
        }],
        &[3, 6, 12],
    );
    assert!(esc_rej_state.creative.running_gag.is_none());
    assert_eq!(esc_rej_state.creative.ended_running_gags.len(), 1);
    assert_eq!(
        esc_rej_state.creative.ended_running_gags[0].status,
        RunningGagStatus::Dropped
    );
}

#[test]
fn wish_surface_priority_foreground_filter_rejections_and_reconcile() {
    use crate::components::planning::drama::events::{
        CharacterWish, FactReview, WishEvaluation, WishEvaluationVerdict, WishGateVerdict,
        WishStatus, WishSurfaceMode,
    };
    use crate::components::planning::proposals::{
        Proposal, ProposalContent, ProposalRejection, RejectionRecord, RejectionScope,
    };

    const NOW: &str = "2026-10-01T12:00:00Z";
    let (mut config, mut assessment, actors) = intervention_fixture();
    config.event_designer_mut().wish.enabled = true;
    config.event_designer_mut().wish.turn_pressure = 16.0;
    config.event_designer_mut().wish.probability_divisor = 16.0;
    config.event_designer_mut().wish.surface_cooldown_turns = 2;
    config.event_designer_mut().wish.max_unperformed_attempts = 2;
    config.event_designer_mut().wish.max_dormant_turns = 10;
    let checked = config.check(&actors).unwrap();

    let make_wish = |id: &str, owner: &str, partner: Option<&str>, turn: usize| CharacterWish {
        id: id.into(),
        owner: owner.into(),
        facet_id: "f0".into(),
        preferred_partner: partner.map(str::to_owned),
        wish: format!("wish {id}"),
        origin_turn: turn,
        status: WishStatus::Dormant,
        surfaced_turn: None,
        unperformed_attempts: 0,
        closed_reason: None,
    };

    let mut state = DramaState {
        pressure: 3.5,
        cooldown_remaining: 1,
        ..Default::default()
    };
    state.creative.wishes = vec![
        make_wish("w_offscreen_partner", "a", Some("c"), 5),
        make_wish("w_player", "a", Some("player"), 5),
        make_wish("w_aged", "b", None, 1),
    ];
    // Foreground only contains a (b and c are offscreen).
    let foreground = vec!["a".to_owned()];
    assessment.eligibility[1].present = false;
    assessment.eligibility[1].available = false;
    assessment.eligibility[2].present = false;
    assessment.eligibility[2].available = false;
    let candidates: Vec<_> = assessment
        .eligibility
        .iter()
        .map(|e| Candidate::at_boundary(e, foreground.contains(&e.actor)))
        .collect();

    // w_aged turns >= 10 -> expired by max_dormant_turns;
    // w_offscreen_partner has ActNow with offscreen 'c' -> filtered out locally by foreground!
    // w_player has ActNow with 'player' -> valid and surfaces!
    let gate = WishGateVerdict::new(vec![
        WishEvaluation {
            id: "w_offscreen_partner".into(),
            verdict: WishEvaluationVerdict::ActNow,
        },
        WishEvaluation {
            id: "w_player".into(),
            verdict: WishEvaluationVerdict::ActNow,
        },
        WishEvaluation {
            id: "w_aged".into(),
            verdict: WishEvaluationVerdict::OwnerOffscreen,
        },
    ])
    .unwrap();
    let ctx = DramaAdvanceContext {
        writer_policy: crate::components::planning::config::WriterPolicy {
            character_probability: 1.0,
            plot_probability: 1.0,
            motive_probability: 1.0,
        },
        checked_motive: None,
        config: &checked,
        committed_foreground: &foreground,
        player: "player",
        seed: "wish-advance-seed",
        turn: 11,
        at: NOW,
        minutes: 5.0,
    };
    let decision = state
        .advance_round_state(
            &ctx,
            &assessment,
            &foreground,
            &candidates,
            vec![],
            advance::AdvanceGates {
                turn_tone: None,
                environment: None,
                wish: Some(&gate),
                wish_seed_trace: None,
                scene_transition: false,
            },
        )
        .unwrap();
    assert!(matches!(
        decision.target,
        Some(CreativeTarget::WishSurface {
            ref wish_id,
            surface_mode: WishSurfaceMode::ActNow
        }) if wish_id == "w_player"
    ));
    // Ordinary cooldown still ticks when a wish is selected.
    assert_eq!(state.pressure, 3.5);
    assert_eq!(state.cooldown_remaining, 0);
    assert_eq!(state.creative.wishes[0].status, WishStatus::Dormant);
    assert_eq!(state.creative.wishes[1].status, WishStatus::Surfaced);
    assert_eq!(state.creative.wishes[2].status, WishStatus::Expired);
    assert_eq!(
        state
            .creative
            .selected_wish
            .as_ref()
            .map(|s| s.wish_id.as_str()),
        Some("w_player")
    );

    // CurrentProposal rejection restores Surfaced -> Dormant and clears selected_wish.
    let surfaced_wish = state.creative.wishes[1].clone();
    state.reject_proposals(
        &[RejectionRecord {
            turn: 11,
            original: Proposal {
                reference: "wish:w_player:turn-11".into(),
                content: ProposalContent::Wish {
                    wish_id: "w_player".into(),
                    wish: surfaced_wish.clone(),
                },
            },
            sources: vec![],
            rejection: ProposalRejection {
                proposal_ref: "wish:w_player:turn-11".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "wrong moment".into(),
                basis: "observed".into(),
            },
        }],
        &[3, 6, 12],
    );
    assert!(state.creative.selected_wish.is_none());
    assert_eq!(state.creative.wishes[1].status, WishStatus::Dormant);
    assert_eq!(state.creative.wishes[1].surfaced_turn, None);

    // Re-surface and test T+1 unperformed counter -> Dormant then Expired on 2nd unperformed.
    for expected_status in [WishStatus::Dormant, WishStatus::Expired] {
        state.creative.wishes[1].status = WishStatus::Surfaced;
        state.creative.wishes[1].surfaced_turn = Some(12);
        state.creative.selected_wish = Some(super::events::SelectedWish {
            wish_id: "w_player".into(),
            surface_mode: WishSurfaceMode::MentionAhead,
        });
        state.creative = state
            .creative
            .reconciled(
                &FactReview {
                    candidates: vec![],
                    amendments: vec![],
                    hooks: vec![],
                    running_gag: None,
                    reactive_performed: None,
                    environment_performed: None,
                    wish_performed: Some(false),
                },
                &[],
                NOW,
                12,
                5,
                2,
                8,
                2,
                2,
                &[3, 6, 12],
            )
            .unwrap();
        assert_eq!(state.creative.wishes[1].status, expected_status);
    }

    // Test wish_performed = true sets Realized, resets wish_pressure, sets wish_cooldown_remaining = 2.
    state.creative.wishes[0].status = WishStatus::Surfaced;
    state.creative.wishes[0].surfaced_turn = Some(13);
    state.creative.wish_pressure = 12.0;
    state.creative.selected_wish = Some(super::events::SelectedWish {
        wish_id: "w_offscreen_partner".into(),
        surface_mode: WishSurfaceMode::MentionAhead,
    });
    state.creative = state
        .creative
        .reconciled(
            &FactReview {
                candidates: vec![],
                amendments: vec![],
                hooks: vec![],
                running_gag: None,
                reactive_performed: None,
                environment_performed: None,
                wish_performed: Some(true),
            },
            &[],
            NOW,
            14,
            5,
            2,
            8,
            2,
            2,
            &[3, 6, 12],
        )
        .unwrap();
    assert_eq!(state.creative.wishes[0].status, WishStatus::Realized);
    assert_eq!(state.creative.wish_pressure, 0.0);
    assert_eq!(state.creative.wish_cooldown_remaining, 2);

    // FuturePlan rejection expires a Surfaced wish with closed_reason.
    state.creative.wishes[0].status = WishStatus::Surfaced;
    state.creative.selected_wish = Some(super::events::SelectedWish {
        wish_id: "w_offscreen_partner".into(),
        surface_mode: WishSurfaceMode::ActNow,
    });
    state.reject_proposals(
        &[RejectionRecord {
            turn: 15,
            original: Proposal {
                reference: "wish:w_offscreen_partner:turn-15".into(),
                content: ProposalContent::Wish {
                    wish_id: "w_offscreen_partner".into(),
                    wish: state.creative.wishes[0].clone(),
                },
            },
            sources: vec![],
            rejection: ProposalRejection {
                proposal_ref: "wish:w_offscreen_partner:turn-15".into(),
                scope: RejectionScope::FuturePlan {
                    impact: "drop wish".into(),
                },
                faulty_premise: "conflict with world".into(),
                basis: "observed".into(),
            },
        }],
        &[3, 6, 12],
    );
    assert!(state.creative.selected_wish.is_none());
    assert_eq!(state.creative.wishes[0].status, WishStatus::Expired);
    assert_eq!(
        state.creative.wishes[0].closed_reason.as_deref(),
        Some("conflict with world")
    );
}

#[test]
fn eligibility_wire_rejects_present_and_intervention_assessment_requires_pending_requests() {
    let wire = serde_json::json!({
        "actor": "a",
        "available": true,
        "exclusions": [],
        "active_facets": []
    });
    let decoded: Eligibility = serde_json::from_value(wire.clone()).unwrap();
    assert!(!decoded.present);

    let mut with_present = wire.clone();
    with_present["present"] = serde_json::json!(true);
    assert!(serde_json::from_value::<Eligibility>(with_present).is_err());

    let schema =
        serde_json::to_value(schemars::schema_for!(crate::components::planning::PersonaResult))
            .unwrap();
    let props = schema["$defs"]["Eligibility"]["properties"]
        .as_object()
        .unwrap();
    assert!(props.get("present").is_none());
    assert_eq!(props.len(), 4);

    let missing_pending = serde_json::json!({
        "reviews": [],
        "eligibility": [wire],
        "facts": {"amendments":[],"candidates":[],"hooks": [], "running_gag": null, "reactive_performed": null, "environment_performed": null, "wish_performed": null},
        "activity_turns": [],
    });
    assert!(serde_json::from_value::<InterventionAssessment>(missing_pending).is_err());
}

#[test]
fn independent_policies_allow_both_either_or_neither_and_preserve_gag_lifecycle() {
    use super::events::{
        RunningGag, RunningGagOrigin, RunningGagStatus, TurnToneCategory, TurnToneVerdict,
    };
    use crate::components::planning::config::WriterPolicy;
    let (mut cfg, assessment, actors) = fixture();
    cfg.event_designer_mut().reactive_comedy.enabled = true;
    cfg.event_designer_mut().reactive_comedy.probability = 1.0;
    cfg.event_designer_mut().comedy_escalation.enabled = true;
    cfg.event_designer_mut().facet_comedy.enabled = true;
    cfg.event_designer_mut().facet_comedy.probability = 1.0;
    *cfg.turn_pressure_mut() = 20.0;
    let checked = cfg.check(&actors).unwrap();
    let tone = TurnToneVerdict {
        interaction_targets: vec![],
        tone_category: TurnToneCategory::Riffable,
    };
    let candidates: Vec<_> = assessment
        .eligibility
        .iter()
        .map(|e| Candidate::at_boundary(e, true))
        .collect();
    let run =
        |mut state: DramaState, assessment: &InterventionAssessment, people: bool, plot: bool| {
            let ctx = DramaAdvanceContext {
                writer_policy: WriterPolicy {
                    character_probability: f64::from(u8::from(people)),
                    plot_probability: f64::from(u8::from(plot)),
                    motive_probability: 0.0,
                },
                checked_motive: None,
                config: &checked,
                committed_foreground: &actors,
                player: "player",
                seed: "independent-policy",
                turn: 2,
                at: "2026-09-06T08:05:00Z",
                minutes: 1.0,
            };
            let result = state
                .advance_round_state(
                    &ctx,
                    assessment,
                    &actors,
                    &candidates,
                    vec![],
                    advance::AdvanceGates {
                        turn_tone: Some(&tone),
                        environment: None,
                        wish: None,
                        wish_seed_trace: None,
                        scene_transition: false,
                    },
                )
                .unwrap();
            (state, result.target)
        };
    for people in [true, false] {
        for plot in [true, false] {
            let (state, target) = run(DramaState::default(), &assessment, people, plot);
            assert_eq!(!state.directions.is_empty(), people);
            assert_eq!(
                matches!(target, Some(CreativeTarget::ReactiveComedy { .. })),
                plot
            );
            if !plot {
                assert!(target.is_none());
            }
            if !people {
                assert_eq!(state.pressure, 0.0);
            }
        }
    }
    let mut prior = DramaState::default();
    prior.creative.running_gag = Some(RunningGag {
        id: "ongoing".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "mixup".into(),
        actors: vec!["a".into()],
        current_beat: 1,
        prior_beats: vec!["one".into()],
        pending_beat_review: false,
        pending_resolution: false,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 1,
    });
    let (_, target) = run(prior.clone(), &assessment, false, false);
    assert!(matches!(
        target,
        Some(CreativeTarget::ComedyEscalation { .. })
    ));
    prior.creative.running_gag.as_mut().unwrap().actors = vec!["offstage".into()];
    let (blocked, _) = run(prior, &assessment, false, true);
    assert!(blocked.directions.is_empty() && blocked.creative.running_gag.is_none());
    assert_eq!(
        blocked.creative.ended_running_gags[0].status,
        RunningGagStatus::Dropped
    );
}
