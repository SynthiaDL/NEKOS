use super::*;
use crate::components::context::StoryContext;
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
            writer_contracts: None,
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
                    probability: 0.0,
                    writer_contracts: None,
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
                    probability: 1.0,
                    writer_contracts: None,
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
                writer_contracts: None,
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
                writer_contracts: None,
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
                writer_contracts: None,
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
    let plan = CreativeUpdate::prepare(&planner).unwrap().unwrap();
    let updated = plan.state;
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
    let update = CreativeUpdate::prepare(&owner).unwrap().unwrap();
    let before = other.state().clone();
    assert!(other.apply_creative_state(update.clone()).is_err());
    assert_eq!(other.state(), &before);
    let stale = CreativeUpdate::prepare(&owner).unwrap().unwrap();
    owner.apply_creative_state(update.clone()).unwrap();
    let after = owner.state().clone();
    assert!(owner.apply_creative_state(update).is_err());
    assert_eq!(owner.state(), &after);
    let after = owner.state().clone();
    assert!(owner.apply_creative_state(stale).is_err());
    assert_eq!(owner.state(), &after);
    assert!(CreativeUpdate::prepare(&owner).unwrap().is_none());
}

#[test]
fn environment_reserves_a_turn_without_designing_or_resetting_pressure() {
    use super::super::drama::events::{EnvironmentTier, EnvironmentTriggerKind};
    let config = creative_test_settings();
    let mut state = DramaState::default();
    state.creative.environment_pressure = 4.0;
    let decision = super::super::drama::RoundDecision {
        allow_event_design: true,
        target: Some(super::super::drama::CreativeTarget::Environment {
            trigger_kind: EnvironmentTriggerKind::MidScene,
            departure_tier: EnvironmentTier::Offbeat,
        }),
    };
    assign_opportunity(&decision, config.drama().unwrap(), "input", 11, &mut state).unwrap();
    let pending = state.creative.pending_environment_review.as_ref().unwrap();
    assert_eq!(pending.turn, 11);
    assert_eq!(pending.trigger_kind, EnvironmentTriggerKind::MidScene);
    assert_eq!(pending.departure_tier, EnvironmentTier::Offbeat);
    assert!(state.creative.selected_environment.is_none());
    assert!(state.creative.recent_realized_environments.is_empty());
    assert_eq!(state.creative.environment_cooldown_remaining, 0);
    assert!((state.creative.environment_pressure - 4.0).abs() < f64::EPSILON);
    assert!(crate::components::planning::proposals::catalog(&state, 11).is_empty());
}
