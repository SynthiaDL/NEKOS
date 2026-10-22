use nekos::components::context::StoryContext;
use nekos::components::planning::WorldPlanningSession;
use nekos::components::planning::state::PlanningState;
use nekos::contracts::persistence::Session;

pub(super) fn planner() -> WorldPlanningSession {
    planner_with_drama(false)
}

pub(super) fn planner_with_drama(enabled: bool) -> WorldPlanningSession {
    planner_with_history(enabled, vec![])
}

pub(super) fn planner_with_history(
    enabled: bool,
    transcript: Vec<nekos::components::context::TranscriptTurn>,
) -> WorldPlanningSession {
    let mut p = crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap();
    crate::typestate::edit_drama(&mut p, |d| {
        *d.enabled_mut() = enabled;
        d.characterizations_mut().enabled = false;
    });
    let context = StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "嘉祥".into(),
            last_turn_id: None,
            context_revision: 0,
            scene_id: None,
            fork_origin: None,
        },
        current_time: "2026-01-01T00:00:00Z".into(),
        scene_context: String::new(),
        transcript,
    };
    WorldPlanningSession::new(
        PlanningState::default(),
        &nekos::components::planning::config::CheckedPlanningConfig::new(
            p.planner.as_ref().unwrap().clone(),
            enabled.then(|| p.drama_designer.unwrap()),
        )
        .unwrap(),
        context,
        String::new(),
        "seed".into(),
    )
    .unwrap()
}

pub(super) fn edit_initial_state(
    planner: &mut WorldPlanningSession,
    edit: impl FnOnce(&mut PlanningState),
) {
    let mut state = planner.state().clone();
    edit(&mut state);
    let mut prompts = crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap();
    crate::typestate::edit_drama(&mut prompts, |config| {
        *config.enabled_mut() = state.drama.is_some();
        config.characterizations_mut().enabled = false;
    });
    *planner = WorldPlanningSession::new(
        state,
        &nekos::components::planning::config::CheckedPlanningConfig::new(
            prompts.planner.as_ref().unwrap().clone(),
            prompts.drama_designer.filter(|d| *d.enabled()),
        )
        .unwrap(),
        planner.context().clone(),
        String::new(),
        "seed".into(),
    )
    .unwrap();
}
