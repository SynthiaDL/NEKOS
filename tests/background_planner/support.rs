use nekos::components::context::StoryContext;
use nekos::components::planning::WorldPlanningSession;
use nekos::components::planning::state::PlanningState;
use nekos::contracts::persistence::Session;

fn settings(enabled: bool) -> &'static nekos::components::planning::config::CheckedPlanningConfig {
    static ENABLED: std::sync::OnceLock<
        nekos::components::planning::config::CheckedPlanningConfig,
    > = std::sync::OnceLock::new();
    static DISABLED: std::sync::OnceLock<
        nekos::components::planning::config::CheckedPlanningConfig,
    > = std::sync::OnceLock::new();
    let owner = if enabled { &ENABLED } else { &DISABLED };
    owner.get_or_init(|| {
        let mut p = crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap();
        crate::typestate::edit_drama(&mut p, |d| {
            *d.enabled_mut() = enabled;
            d.characterizations_mut().enabled = false;
        });
        nekos::components::planning::config::CheckedPlanningConfig::new(
            p.planner.as_ref().unwrap().clone(),
            enabled.then(|| p.drama_designer.unwrap()),
        )
        .unwrap()
    })
}

pub(super) fn planner() -> WorldPlanningSession<'static> {
    planner_with_drama(false)
}

pub(super) fn planner_with_drama(enabled: bool) -> WorldPlanningSession<'static> {
    planner_with_history(enabled, vec![])
}

pub(super) fn planner_with_history(
    enabled: bool,
    transcript: Vec<nekos::components::context::TranscriptTurn>,
) -> WorldPlanningSession<'static> {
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
        settings(enabled),
        context,
        String::new(),
        "seed".into(),
    )
    .unwrap()
}

pub(super) fn edit_initial_state(
    planner: &mut WorldPlanningSession<'static>,
    edit: impl FnOnce(&mut PlanningState),
) {
    let mut state = planner.state().clone();
    edit(&mut state);
    let settings = settings(state.drama.is_some());
    *planner = WorldPlanningSession::new(
        state,
        settings,
        planner.context().clone(),
        String::new(),
        "seed".into(),
    )
    .unwrap();
}
