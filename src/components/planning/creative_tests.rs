use super::*;
fn checked_with_schema(schema: Value, value: Value) -> SchemaValue<SchemaChecked> {
    StructuredRequest {
        logical_context: None,
        name: "fixture".into(),
        instructions: String::new(),
        input: "".into(),
        options: CallOptions::default(),
        schema,
    }
    .check_output(value)
    .unwrap()
}

use crate::components::planning::drama::events::Citation;
use nekos_contracts::persistence::Session;

fn empty_context() -> StoryContext {
    StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "嘉祥".into(),
            last_turn_id: None,
            context_revision: 0,
            scene_id: None,
            fork_origin: None,
        },
        transcript: vec![],
        current_time: "2026-10-01T12:00:00Z".into(),
        scene_context: String::new(),
    }
}

#[test]
fn comedy_draw_is_stable_bounded_and_independent_of_candidate_selection() {
    use crate::components::planning::drama::events::FacetComedyConfig;
    let selections: Vec<_> = [("a", "facet", true), ("b", "facet", true)]
        .into_iter()
        .collect();
    let mut results = BTreeSet::new();
    for n in 0..128 {
        let seed = format!("branch:parent:{n}");
        let before = crate::components::planning::drama::pick(&seed, "opening", &[1; 5]);
        let config = FacetComedyConfig {
            enabled: true,
            probability: 0.25,
        };
        let draw = FacetComedyDraws::prepare_eligible(&config, &seed, &selections);
        assert_eq!(
            draw,
            FacetComedyDraws::prepare_eligible(&config, &seed, &selections)
        );
        let mut reversed = selections.clone();
        reversed.reverse();
        let reverse_draw = FacetComedyDraws::prepare_eligible(&config, &seed, &reversed);
        assert!(draw.facets.iter().eq(reverse_draw.facets.iter().rev()));
        let alone = FacetComedyDraws::prepare_eligible(&config, &seed, &selections[..1]);
        assert_eq!(alone.facets[0], draw.facets[0]);
        assert!(!FacetComedyDraws::prepare_eligible(&config, &seed, &[]).requested);
        assert!(
            draw.facets
                .iter()
                .all(|f| f.eligible && (0.0..1.0).contains(&f.roll.unwrap()))
        );
        assert_ne!(draw.facets[0].roll, draw.facets[1].roll);
        results.insert(draw.requested);
        assert!(
            !FacetComedyDraws::prepare_eligible(
                &FacetComedyConfig {
                    enabled: true,
                    probability: 0.0
                },
                &seed,
                &selections
            )
            .requested
        );
        assert!(
            FacetComedyDraws::prepare_eligible(
                &FacetComedyConfig {
                    enabled: true,
                    probability: 1.0
                },
                &seed,
                &selections
            )
            .requested
        );
        let disabled = FacetComedyDraws::prepare_eligible(
            &FacetComedyConfig {
                enabled: false,
                probability: 1.0,
            },
            &seed,
            &selections,
        );
        assert!(disabled.facets.iter().all(|f| f.roll.is_none()));
        assert!(!disabled.requested);
        let ineligible = FacetComedyDraws::prepare_eligible(
            &FacetComedyConfig {
                enabled: true,
                probability: 1.0,
            },
            &seed,
            &[("a", "facet", false)],
        );
        assert!(!ineligible.requested);
        assert!(!ineligible.facets[0].eligible);
        assert!(ineligible.facets[0].roll.is_none());
        let all = FacetComedyDraws::prepare_eligible(
            &FacetComedyConfig {
                enabled: true,
                probability: 1.0,
            },
            &seed,
            &selections,
        );
        assert!(
            selections
                .iter()
                .all(|(actor, facet_id, _)| all.includes_actor_facet(actor, facet_id))
        );
        assert_eq!(
            before,
            crate::components::planning::drama::pick(&seed, "opening", &[1; 5])
        );
    }
    assert_eq!(results.len(), 2);
}

#[test]
fn payoff_task_uses_canonical_history_policy_and_self_contained_hook_view() {
    use crate::components::context::{
        ContextKind, PrefixScope, SnapshotIsolation, TranscriptTurn,
    };
    use crate::components::planning::drama::events::{Hook, HookStatus};
    use nekos_contracts::persistence::ArchivedTurn;

    let settings = crate::planning_test_support::fixture::checked();
    let config = settings.drama().unwrap();
    let retain_turns = config
        .event_designer()
        .payoff
        .history
        .retain_turns()
        .unwrap();
    let total_turns = retain_turns + 4;
    let transcript: Vec<TranscriptTurn> = (1..=total_turns)
        .map(|n| TranscriptTurn {
            turn: ArchivedTurn {
                id: format!("turn-{n}"),
                session_id: "session".into(),
                parent_turn_id: (n > 1).then(|| format!("turn-{}", n - 1)),
                request_id: format!("req-{n}"),
                turn_sequence: n as u64,
                user_input: format!("input-{n}"),
                end_time: "2026-10-01T12:00:00Z".into(),
            },
            narrative: format!("narrative-{n}"),
        })
        .collect();
    let context = StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "嘉祥".into(),
            last_turn_id: Some(format!("turn-{total_turns}")),
            context_revision: 0,
            scene_id: None,
            fork_origin: None,
        },
        transcript,
        current_time: "2026-10-01T12:30:00Z".into(),
        scene_context: String::new(),
    };
    let recent_turn = total_turns - 1;
    let hook = Hook {
        id: "old-hook".into(),
        detail: "early setup detail".into(),
        earliest_time: Some("2026-10-01T12:15:00Z".into()),
        status: HookStatus::Ready,
        evidence: vec![
            Citation { turn: 1 },
            Citation { turn: 2 },
            Citation { turn: 2 },
            Citation { turn: recent_turn },
        ],
        ready_since: Some(3),
        payoff_backoff_until_turn: None,
        payoff_miss_count: 0,
        created_turn: 2,
        created_at: "2026-10-01T12:02:00Z".into(),
    };
    let creative = CreativePlanning {
        origin: PlanningBoundaryId::new(),
        preparation: CreativePreparationId::new(),
        state: DramaState::default(),
        config,
        context: &context,
        seed: "seed".into(),
        input: "continue".into(),
        visible_changes: None,
        through_time: None,
        turn: total_turns + 1,
        attempt: "attempt",
        request_id: "request",
        opening: Some(OpeningPlan::Payoff {
            hook,
            foreground: vec!["巧克力".into()],
        }),
    };

    let task = creative.opening_task().unwrap().unwrap();
    assert!(task.committed_turns.is_empty());

    let payload: Value = serde_json::from_str(&task.request.input.text()).unwrap();
    assert!(payload.get("scene").is_none());
    assert!(payload.get("committed_turns").is_none());
    assert!(payload.get("recent_events").is_none());
    assert!(payload.get("player_character").is_none());
    assert!(payload.get("candidate_count").is_none());
    assert_eq!(payload["task"]["detail"], "early setup detail");
    assert!(payload["task"].get("trigger_window").is_none());
    assert_eq!(payload["task"]["earliest_time"], "2026-10-01T12:15:00Z");
    assert_eq!(
        payload["task"]["evidence"],
        json!([1, 2, recent_turn])
    );
    assert!(
        task.request
            .instructions
            .contains(&format!(
                "## 候选数量上限（candidate_count）\n{}",
                config.event_designer().payoff.candidate_count
            ))
    );
    let logical = task.request.logical_context.as_ref().unwrap();
    assert_eq!(
        logical.kind,
        ContextKind::Snapshot {
            isolation: SnapshotIsolation::Linear
        }
    );
    assert_eq!(logical.prefix_scope, PrefixScope::Private);
    assert_eq!(
        logical.compaction,
        config.event_designer().payoff.history.compaction_policy()
    );
    assert_eq!(logical.required_from_entry_id, None);
    assert_eq!(logical.history.len(), total_turns);
    let authority = logical.authority.as_ref().unwrap();
    let expected_ids: Vec<String> = (1..=total_turns).map(|n| format!("turn-{n}")).collect();
    assert_eq!(authority.committed_turn_ids, expected_ids);
}

#[test]
fn selected_opening_rejects_casting_changes_and_accepts_a_prepared_revision() {
    let original = ComedyOpening {
        mode: crate::components::planning::drama::events::ComedyBeatMode::Closing,
        buildup: "first".into(),
        punch: "line".into(),
        aftershock: Some("after".into()),
        actors: vec!["a".into(), "b".into()],
        selection_actors: vec!["a".into()],
        unresolved: None,
        gag_premise: None,
    };
    let mut selected = SelectedOpening {
        origin: CreativePreparationId::new(),
        revision: OpeningRevisionId::new(),
        content: SelectedContent::Comedy {
            allow_gag_premise: true,
            task: ComedyTask {
                direction_id: "fixture".into(),
                selections: vec![],
            },
            constraints: super::super::designer::OpeningConstraints {
                foreground: vec!["a".into(), "b".into()],
                required: vec!["a".into()],
                counterparts: vec!["b".into()],
            },
            opening: original.clone(),
        },
    };
    let mut invalid = original.clone();
    invalid.actors.push("c".into());
    let revision_schema = ComedyOpenings::schema(1).unwrap();
    assert!(
        selected
            .prepare_revision(
                checked_with_schema(revision_schema.clone(), json!({"candidates":[invalid]})),
                "player"
            )
            .is_err()
    );
    assert_eq!(selected.comedy_opening(), Some(&original));
    let mut revised = original;
    revised.buildup = "revised".into();
    let prepared = selected
        .prepare_revision(
            checked_with_schema(revision_schema.clone(), json!({"candidates":[revised]})),
            "player",
        )
        .unwrap();
    let mut other = SelectedOpening {
        origin: CreativePreparationId::new(),
        revision: OpeningRevisionId::new(),
        content: selected.content.clone(),
    };
    let foreign = selected
        .prepare_revision(
            checked_with_schema(revision_schema.clone(), json!({"candidates":[revised]})),
            "player",
        )
        .unwrap();
    let before = other.comedy_opening().cloned();
    assert!(other.accept_revision(foreign).is_err());
    assert_eq!(other.comedy_opening().cloned(), before);
    let stale = selected
        .prepare_revision(
            checked_with_schema(revision_schema, json!({"candidates":[revised]})),
            "player",
        )
        .unwrap();
    selected.accept_revision(prepared).unwrap();
    let after = selected.comedy_opening().cloned();
    assert!(selected.accept_revision(stale).is_err());
    assert_eq!(selected.comedy_opening().cloned(), after);
    assert_eq!(selected.comedy_opening().unwrap().buildup, "revised");
    assert_eq!(selected.comedy_opening().unwrap().actors, ["a", "b"]);
}
fn ready_payoff_hook() -> crate::components::planning::drama::events::Hook {
    use crate::components::planning::drama::events::Citation;
    use crate::components::planning::drama::events::HookStatus;
    crate::components::planning::drama::events::Hook {
        id: "ready".into(),
        detail: "existing detail".into(),
        earliest_time: None,
        status: HookStatus::Ready,
        evidence: vec![Citation { turn: 1 }],
        ready_since: Some(1),
        payoff_backoff_until_turn: None,
        payoff_miss_count: 0,
        created_turn: 1,
        created_at: "2026-10-01T12:00:00Z".into(),
    }
}
fn settle(planner: &mut WorldPlanningSession) {
    use crate::components::planning::WorldUpdate;
    use crate::components::planning::drama::{Eligibility, InterventionAssessment};
    use crate::components::planning::output::WorldPlanningUpdate;
    let foreground = planner.drama_config().unwrap().characters().to_vec();
    let assessment = InterventionAssessment {
        eligibility: foreground
            .iter()
            .map(|actor| Eligibility {
                actor: actor.clone(),
                available: false,
                present: false,
                exclusions: vec![],
                active_facets: vec![],
            })
            .collect(),
        reviews: vec![],
        facts: crate::components::planning::drama::events::FactReview::default(),
        activity_turns: vec![],
        pending_requests: vec![],
    };
    let value = WorldPlanningUpdate {
        background: crate::components::planning::background::BackgroundUpdate {
            target_time: planner.context().current_time.clone(),
            foreground,
            visible: vec![],
            updates: vec![],
            offscreen_exits: vec![],
        },
        drama: Some(assessment),
        appearances: vec![],
    };
    WorldUpdate::new(value)
        .prepare(planner)
        .unwrap()
        .apply(planner)
        .unwrap();
}
fn creative_test_settings() -> crate::components::planning::config::CheckedPlanningConfig {
    let config = crate::planning_test_support::fixture::checked();
    let (mut planning, drama) = config.into_unchecked();
    planning.relationships.enabled = false;
    crate::components::planning::config::CheckedPlanningConfig::new(planning, drama).unwrap()
}
fn settled_planner(payoff: bool) -> WorldPlanningSession<'static> {
    static SETTINGS: std::sync::OnceLock<
        crate::components::planning::config::CheckedPlanningConfig,
    > = std::sync::OnceLock::new();
    let settings = SETTINGS.get_or_init(creative_test_settings);
    let mut world = crate::components::planning::state::PlanningState::default();
    if payoff {
        world
            .drama
            .as_mut()
            .unwrap()
            .creative
            .hooks
            .push(ready_payoff_hook());
    }
    let mut planner = WorldPlanningSession::new(
        crate::components::planning::state::StoredPlanningState::new(world)
            .check()
            .unwrap(),
        settings,
        empty_context(),
        "continue".into(),
        "root".into(),
        "fixture-writer",
    )
    .unwrap();
    settle(&mut planner);
    planner
}
#[test]
fn creative_updates_reject_other_sessions_stale_boundaries_and_reapplication_atomically() {
    let mut owner = settled_planner(false);
    let mut other = settled_planner(false);
    let update = CreativePlanning::new(&owner, "root", "attempt", "request")
        .unwrap()
        .unwrap()
        .finish(None)
        .unwrap();
    let before = other.state().clone();
    assert!(other.apply_creative_state(update.clone()).is_err());
    assert_eq!(other.state(), &before);
    let stale = CreativePlanning::new(&owner, "root", "attempt", "request")
        .unwrap()
        .unwrap()
        .finish(None)
        .unwrap();
    owner.apply_creative_state(update.clone()).unwrap();
    let after = owner.state().clone();
    assert!(owner.apply_creative_state(update).is_err());
    assert_eq!(owner.state(), &after);
    let after = owner.state().clone();
    assert!(owner.apply_creative_state(stale).is_err());
    assert_eq!(owner.state(), &after);
    assert!(
        CreativePlanning::new(&owner, "root", "attempt", "request")
            .unwrap()
            .is_none()
    );
}
fn payoff_selection(creative: &CreativePlanning<'_>) -> OpeningSelection {
    let count = creative.config.event_designer().payoff.candidate_count;
    let candidates: Vec<_> = (0..count)
        .map(|_| Opening {
            cue: "begin".into(),
            actors: vec!["巧克力".into()],
            selection_actors: vec!["巧克力".into()],
        })
        .collect();
    creative
        .choose(checked_with_schema(
            Openings::schema(count).unwrap(),
            json!({"candidates": candidates}),
        ))
        .unwrap()
}
#[test]
fn selected_variants_preserve_generation_task_and_review_projection() {
    use super::super::designer::EscalationDecision;
    use crate::components::planning::drama::events::{
        EnvironmentTier, EnvironmentTriggerKind,
    };
    let planner = settled_planner(true);
    let mut creative = CreativePlanning::new(&planner, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    let foreground = vec!["巧克力".into()];
    let comedy = json!({"mode":"closing","buildup":"buildup",
        "punch":"line","aftershock":null,"actors":foreground,
        "selection_actors":[],"unresolved":null,"gag_premise":null});
    let payoff = json!({"cue":"begin","actors":foreground,
        "selection_actors":[]});
    let plans = [
        (
            OpeningPlan::Comedy {
                task: ComedyTask {
                    direction_id: "direction".into(),
                    selections: vec![],
                },
                constraints: super::super::designer::OpeningConstraints {
                    foreground: foreground.clone(),
                    required: vec![],
                    counterparts: vec![],
                },
                comedy: FacetComedyDraws::prepare_eligible(
                    &creative.config.event_designer().facet_comedy,
                    "seed",
                    &[],
                ),
                allow_gag_premise: false,
            },
            json!({"candidates":[comedy.clone()]}),
        ),
        (
            OpeningPlan::ReactiveComedy {
                task: ReactiveComedyTask {
                    interaction_targets: vec![],
                    pending_requests: vec![],
                },
                foreground: foreground.clone(),
            },
            json!({"candidates":[comedy.clone()]}),
        ),
        (
            OpeningPlan::ComedyEscalation {
                task: ComedyEscalationTask {
                    gag_id: "gag".into(),
                    premise: "premise".into(),
                    actors: foreground.clone(),
                    next_beat: 2,
                    prior_beats: vec!["first beat".into()],
                    past_soft_horizon: false,
                    allowed_decisions: vec![EscalationDecision::Resolve],
                },
                foreground: foreground.clone(),
            },
            json!({"decision":"resolve","opening":comedy}),
        ),
        (
            OpeningPlan::Payoff {
                hook: ready_payoff_hook(),
                foreground: foreground.clone(),
            },
            json!({"candidates":vec![payoff; 2]}),
        ),
        (
            OpeningPlan::EnvironmentDesign {
                task: EnvironmentDesignTask {
                    trigger_kind: EnvironmentTriggerKind::MidScene,
                    departure_tier: EnvironmentTier::Everyday,
                    recent_realized_environments: vec![],
                },
                foreground,
            },
            json!({"candidates":[{"condition":"sunlight","sensory_details":["warm"]}]}),
        ),
    ];
    for (plan, raw) in plans {
        let expected_task = serde_json::to_value(&plan).unwrap();
        let expected_foreground = plan.foreground().to_vec();
        creative.opening = Some(plan);
        let request = creative.opening_task().unwrap().unwrap();
        let generation: Value = serde_json::from_str(&request.request.input.text()).unwrap();
        assert!(generation.get("facet_comedy").is_none());
        assert!(generation.get("phase").is_none());
        assert!(generation.get("player_character").is_none());
        assert!(generation.get("candidate_count").is_none());
        let selection = creative
            .choose(request.request.check_output(raw).unwrap())
            .unwrap();
        let OpeningOutcome::Selected(selected) = selection.outcome else {
            panic!("expected selected opening")
        };
        assert_eq!(selected.task_payload().unwrap(), expected_task);
        assert_eq!(selected.foreground(), expected_foreground);
        if selected.comedy_opening().is_some() {
            let request = creative.task(CreativeRequest::Review(&selected)).unwrap();
            assert_eq!(
                request.request.logical_context.as_ref().unwrap().kind,
                crate::components::context::ContextKind::Snapshot {
                    isolation: crate::components::context::SnapshotIsolation::Strict
                }
            );
            let review: Value = serde_json::from_str(&request.request.input.text()).unwrap();
            assert!(review.get("facet_comedy").is_none());
            assert!(review.get("scene").is_none());
            assert!(review.get("committed_turns").is_none());
            for field in ["task", "foreground"] {
                assert_eq!(review[field], generation[field], "{field}");
            }
            assert_eq!(
                review["selected_opening"],
                serde_json::to_value(selected.comedy_opening()).unwrap()
            );
        }
    }
}

#[test]
fn selections_cannot_cross_preparations() {
    let planner = settled_planner(true);
    let a = CreativePlanning::new(&planner, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    let b = CreativePlanning::new(&planner, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    let mut left = payoff_selection(&a);
    let selected = left.selected_mut().unwrap();
    assert!(selected.review_task(&b).is_err());
    assert!(b.finish(Some(left)).is_err());
    assert!(a.finish(None).is_err());
}
#[test]
fn diagnostics_and_prompt_edits_do_not_change_creative_selection() {
    let planning = creative_test_settings();
    let characters = planning.characters.clone();
    let first = planning.drama().cloned().unwrap();
    let mut second: DramaConfig = first.clone().into_unchecked();
    second.event_designer_mut().payoff.instructions = "independent replacement prompt".into();
    let second = second.check(&characters).unwrap();
    let context = empty_context();
    let mut world = crate::components::planning::state::PlanningState::default();
    world.background.foreground = vec!["巧克力".into()];
    world
        .drama
        .as_mut()
        .unwrap()
        .creative
        .hooks
        .push(ready_payoff_hook());
    let mut changed = world.clone();
    let state = changed.drama.as_mut().unwrap();
    state.last_trace = Some(json!({"diagnostic_only":"changed"}));
    state.creative.opening_trace = Some(json!({"diagnostic_only":"also changed"}));
    let mut left = WorldPlanningSession::new(
        crate::components::planning::state::StoredPlanningState::new(world)
            .check()
            .unwrap(),
        &planning,
        context.clone(),
        "continue".into(),
        "root".into(),
        "fixture-writer",
    )
    .unwrap();
    let second_planning = crate::components::planning::config::CheckedPlanningConfig::new(
        crate::components::planning::config::PlanningConfig::from_data(
            planning.planner().clone(),
        ),
        Some(second.clone()),
    )
    .unwrap();
    let mut right = WorldPlanningSession::new(
        crate::components::planning::state::StoredPlanningState::new(changed)
            .check()
            .unwrap(),
        &second_planning,
        context.clone(),
        "continue".into(),
        "root".into(),
        "fixture-writer",
    )
    .unwrap();
    settle(&mut left);
    settle(&mut right);
    let a = CreativePlanning::new(&left, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    let b = CreativePlanning::new(&right, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    assert_eq!(a.seed, b.seed);

    assert_ne!(
        a.opening_task().unwrap().unwrap().request.instructions,
        b.opening_task().unwrap().unwrap().request.instructions
    );
    assert!(
        !b.opening_task()
            .unwrap()
            .unwrap()
            .request
            .input
            .text()
            .contains("diagnostic_only")
    );
    let candidates: Vec<_> = (0..first.event_designer().payoff.candidate_count)
        .map(|n| Opening {
            cue: format!("candidate-{n}"),
            actors: vec!["巧克力".into()],
            selection_actors: vec!["巧克力".into()],
        })
        .collect();
    let raw = json!({"candidates":candidates});
    let payoff_schema = Openings::schema(first.event_designer().payoff.candidate_count).unwrap();
    let selected_a = a
        .choose(checked_with_schema(payoff_schema.clone(), raw.clone()))
        .unwrap();
    let selected_b = b.choose(checked_with_schema(payoff_schema, raw)).unwrap();
    left.apply_creative_state(a.finish(Some(selected_a)).unwrap())
        .unwrap();
    right
        .apply_creative_state(b.finish(Some(selected_b)).unwrap())
        .unwrap();
    assert_eq!(
        left.state()
            .drama
            .as_ref()
            .unwrap()
            .creative
            .selected_payoff,
        right
            .state()
            .drama
            .as_ref()
            .unwrap()
            .creative
            .selected_payoff
    );
}

#[test]
fn single_beat_rejects_gag_premise_and_two_tier_escalation_enforces_schema_bounds() {
    use super::super::designer::{
        ComedyEscalationOutput, EscalationDecision, OpeningConstraints,
        allowed_escalation_decisions,
    };
    use super::super::drama::events::{ComedyBeatMode, ComedyOpening, ComedyOpenings};

    let constraints = OpeningConstraints {
        foreground: vec!["a".into(), "b".into()],
        required: vec!["a".into()],
        counterparts: vec!["b".into()],
    };
    let with_premise = ComedyOpenings::new(vec![ComedyOpening {
        mode: ComedyBeatMode::Volley,
        buildup: "buildup".into(),
        punch: "line".into(),
        aftershock: Some("after".into()),
        actors: vec!["a".into(), "b".into()],
        selection_actors: vec!["a".into()],
        unresolved: Some("next".into()),
        gag_premise: Some("ongoing bit".into()),
    }]);
    assert!(
        with_premise
            .clone()
            .check_comedy(&constraints, 3, false, "player")
            .is_err()
    );
    assert_eq!(
        with_premise
            .check_comedy(&constraints, 3, true, "player")
            .unwrap()
            .indices(),
        &[0]
    );

    // Two-tier beat control (soft_beats = 3, hard_max_beats = 5)
    let (b2, past2) = allowed_escalation_decisions(2, 3, 5, "");
    assert_eq!(
        b2,
        vec![
            EscalationDecision::Escalate,
            EscalationDecision::Resolve,
            EscalationDecision::Drop
        ]
    );
    assert!(!past2);

    let (b3_blank, past3_blank) = allowed_escalation_decisions(3, 3, 5, "   ");
    assert_eq!(
        b3_blank,
        vec![EscalationDecision::Resolve, EscalationDecision::Drop]
    );
    assert!(!past3_blank);
    let schema_static = ComedyEscalationOutput::schema().unwrap();
    let schema_required = schema_static["required"].as_array().unwrap();
    assert!(schema_required.contains(&json!("opening")));
    assert!(!schema_required.contains(&json!("drop_reason")));
    let enum_vals = schema_static["$defs"]["EscalationDecision"]["enum"]
        .as_array()
        .unwrap();
    assert_eq!(
        enum_vals,
        &vec![json!("escalate"), json!("resolve"), json!("drop")]
    );

    let (b3_input, past3_input) = allowed_escalation_decisions(3, 3, 5, "player chimes in");
    assert_eq!(
        b3_input,
        vec![
            EscalationDecision::Escalate,
            EscalationDecision::Resolve,
            EscalationDecision::Drop
        ]
    );
    assert!(past3_input);

    let (b5, past5) = allowed_escalation_decisions(5, 3, 5, "player chimes in");
    assert_eq!(
        b5,
        vec![EscalationDecision::Resolve, EscalationDecision::Drop]
    );
    assert!(!past5);
    let escalate_out = ComedyEscalationOutput::new(
        EscalationDecision::Escalate,
        Some(ComedyOpening {
            mode: ComedyBeatMode::Volley,
            buildup: "b".into(),
            punch: "p".into(),
            aftershock: Some("a".into()),
            actors: vec!["a".into()],
            selection_actors: vec!["a".into()],
            unresolved: Some("u".into()),
            gag_premise: None,
        }),
    );
    assert!(
        escalate_out
            .check(&b5, &["a".into(), "b".into()], "player")
            .is_err()
    );
}
