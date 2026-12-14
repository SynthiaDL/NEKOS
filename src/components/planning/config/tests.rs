use super::*;
use crate::planning_test_support::fixture;

#[test]
fn checked_settings_require_every_enabled_instruction_at_the_boundary() {
    for task in [PlanningTask::Background, PlanningTask::Persona] {
        let (mut planning, drama) = fixture::checked().into_unchecked();
        planning.instructions.remove(&task).unwrap();
        let error = CheckedPlanningConfig::new(planning, drama).unwrap_err();
        assert!(error.to_string().contains(task.configuration_key()));
    }
}

#[test]
fn checked_settings_reject_a_different_drama_roster() {
    let (mut planning, drama) = fixture::checked().into_unchecked();
    planning.characters.reverse();
    assert!(CheckedPlanningConfig::new(planning, drama).is_err());
}

#[test]
fn disabled_drama_does_not_require_its_instructions() {
    let (mut planning, _) = fixture::checked().into_unchecked();
    planning.relationships.enabled = false;
    planning
        .instructions
        .retain(|task, _| matches!(task, PlanningTask::Background | PlanningTask::Foreground));
    let checked = CheckedPlanningConfig::new(planning, None).unwrap();
    assert!(checked.enabled(PlanningTask::Background));
    assert!(!checked.enabled(PlanningTask::Persona));
}

#[test]
fn background_base_prewarm_target_matches_session_background_instructions() {
    let checked = fixture::checked();
    let context = StoryContext {
        session: nekos_contracts::persistence::Session {
            id: "prewarm-session".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: None,
            context_revision: 0,
        },
        current_time: "2026-10-20T12:00:00Z".into(),
        scene_context: "scene".into(),
        transcript: vec![],
    };
    let (prewarm, logical) = checked
        .background_base_prewarm_target(&context, "req-prewarm")
        .unwrap()
        .expect("planning fixture sets shared prefix_scope");
    let session = super::super::WorldPlanningSession::new(
        super::super::state::CheckedPlanningState::initial(),
        &checked,
        context,
        "continue".into(),
        "seed".into(),
        "fixture-writer",
    )
    .unwrap();
    let mut task = session.background_task().unwrap();
    task.bind(session.context(), "req-prewarm", "req-prewarm")
        .unwrap();
    assert_eq!(prewarm.instructions, task.request.instructions);
    assert_eq!(prewarm.schema, task.request.schema);
    let task_logical = task.request.logical_context.as_ref().unwrap();
    assert_eq!(logical.prefix_scope, task_logical.prefix_scope);
    assert_eq!(logical.compaction, task_logical.compaction);
    assert_eq!(logical.kind, task_logical.kind);
}

#[test]
fn checked_settings_validate_logical_windows_and_expose_task_histories() {
    let checked = fixture::checked();
    assert_eq!(
        checked.background_prefix_scope(),
        &PrefixScope::Shared("background_full".into())
    );
    assert_eq!(checked.persona_metric_window(), 8);
    assert_eq!(checked.relationships_opportunity_window(), 8);
    assert_eq!(checked.characterizations_metric_window(), 8);
    let all = checked.all_task_histories();
    assert!(all.iter().any(|(t, _)| *t == PlanningTask::Background));
    assert!(all.iter().any(|(t, _)| *t == PlanningTask::TurnAssessment));
    assert!(!all.iter().any(|(t, _)| *t == PlanningTask::Coupling));
    assert!(all.iter().any(|(t, _)| *t == PlanningTask::WishGeneration));
    assert!(
        all.iter()
            .any(|(t, _)| *t == PlanningTask::ComedyEscalation)
    );
    assert_eq!(
        checked.task_history(PlanningTask::Coupling),
        Some(HistoryPolicy::compact(12000, 8).unwrap())
    );
    assert_eq!(
        checked.task_history(PlanningTask::TurnAssessment),
        Some(HistoryPolicy::compact(40000, 8).unwrap())
    );

    let (planning, drama) = checked.into_unchecked();
    let mut bad_window = planning.clone();
    bad_window.persona_metric_window = 0;
    assert!(CheckedPlanningConfig::new(bad_window, drama.clone()).is_err());

    let mut too_large = planning.clone();
    too_large.relationships_opportunity_window = 1001;
    assert!(CheckedPlanningConfig::new(too_large, drama.clone()).is_err());

    let mut under_retained = planning.clone();
    under_retained.histories.characterizations = HistoryPolicy::compact(65000, 4).unwrap();
    under_retained.characterizations_metric_window = 8;
    let err = CheckedPlanningConfig::new(under_retained, drama.clone()).unwrap_err();
    assert!(err.to_string().contains("planner.characterizations.metric_window"));

    assert!(HistoryPolicy::compact(512, 4).is_err());

    let mut bad_correction = planning.clone();
    bad_correction.protocol_correction = "  ".into();
    assert!(CheckedPlanningConfig::new(bad_correction, drama.clone()).is_err());

    let mut bad_bg_contract = planning;
    bad_bg_contract.background.contract = "  ".into();
    assert!(CheckedPlanningConfig::new(bad_bg_contract, drama).is_err());
}
