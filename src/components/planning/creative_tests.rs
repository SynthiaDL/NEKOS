use super::*;
use nekos_contracts::persistence::Session;
use std::collections::BTreeSet;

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
fn payoff_is_selected_without_a_model_task_and_keeps_only_the_hook_identity() {
    let planner = settled_planner(true);
    let plan = CreativePlanning::new(&planner, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    assert!(plan.opening_task().unwrap().is_none());
    let updated = plan.finish(None).unwrap().state;
    assert_eq!(updated.creative.selected_payoff.unwrap().hook_id, "ready");
    assert_eq!(updated.creative.hooks[0].payoff_miss_count, 0);
    assert_eq!(
        updated.creative.opening_trace.unwrap(),
        json!({"phase":"payoff","hook_id":"ready"})
    );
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
fn environment_plan() -> OpeningPlan {
    use super::super::drama::events::{EnvironmentTier, EnvironmentTriggerKind};
    OpeningPlan::EnvironmentDesign {
        task: EnvironmentDesignTask {
            trigger_kind: EnvironmentTriggerKind::MidScene,
            departure_tier: EnvironmentTier::Everyday,
            recent_realized_environments: vec![],
        },
        foreground: vec!["巧克力".into()],
    }
}

fn environment_selection(creative: &CreativePlanning<'_>) -> OpeningSelection {
    let request = creative.opening_task().unwrap().unwrap();
    let raw = json!({"candidates":[{"condition":"sunlight","sensory_details":["warm"]},{"condition":"rain","sensory_details":["cold"]}]});
    creative
        .choose(request.request.check_output(raw).unwrap())
        .unwrap()
}
#[test]
fn selected_variants_preserve_generation_task_and_foreground() {
    use super::super::designer::EscalationDecision;
    use crate::components::planning::drama::events::{EnvironmentTier, EnvironmentTriggerKind};
    let planner = settled_planner(false);
    let mut creative = CreativePlanning::new(&planner, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    let foreground = vec!["巧克力".into()];
    let comedy = json!({"mode":"closing","buildup":"buildup",
        "punch":"line","aftershock":null,"actors":foreground,
        "selection_actors":[],"unresolved":null,"gag_premise":null});
    let plans = [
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
        assert_eq!(generation["task"], expected_task);
        assert_eq!(generation["foreground"], json!(expected_foreground));
        assert!(matches!(
            selection.outcome,
            OpeningOutcome::Escalation { .. } | OpeningOutcome::Environment { .. }
        ));
    }
}

#[test]
fn selections_cannot_cross_preparations() {
    let planner = settled_planner(false);
    let mut a = CreativePlanning::new(&planner, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    let mut b = CreativePlanning::new(&planner, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    a.opening = Some(environment_plan());
    b.opening = Some(environment_plan());
    let left = environment_selection(&a);
    assert!(b.finish(Some(left)).is_err());
    assert!(a.finish(None).is_err());
}
#[test]
fn diagnostics_and_prompt_edits_do_not_change_creative_selection() {
    let planning = creative_test_settings();
    let characters = planning.characters.clone();
    let first = planning.drama().cloned().unwrap();
    let mut second: DramaConfig = first.clone().into_unchecked();
    second.event_designer_mut().environment.instructions = "independent replacement prompt".into();
    let second = second.check(&characters).unwrap();
    let context = empty_context();
    let mut world = crate::components::planning::state::PlanningState::default();
    world.background.foreground = vec!["巧克力".into()];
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
    let mut a = CreativePlanning::new(&left, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    let mut b = CreativePlanning::new(&right, "root", "attempt", "request")
        .unwrap()
        .unwrap();
    assert_eq!(a.seed, b.seed);
    a.opening = Some(environment_plan());
    b.opening = Some(environment_plan());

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
    let selected_a = environment_selection(&a);
    let selected_b = environment_selection(&b);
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
            .selected_environment,
        right
            .state()
            .drama
            .as_ref()
            .unwrap()
            .creative
            .selected_environment
    );
}

#[test]
fn two_tier_escalation_enforces_schema_bounds() {
    use super::super::designer::{
        ComedyEscalationOutput, EscalationDecision, allowed_escalation_decisions,
    };
    use super::super::drama::events::{ComedyBeatMode, ComedyOpening};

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
