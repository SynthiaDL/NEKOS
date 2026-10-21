use nekos::{
    components::planning::WorldPlanningSession,
    contracts::persistence::Session,
    domain::{turns::CommittedContext, world::WorldState},
    prompt_config::BehaviorConfig,
};

pub(super) fn planner() -> WorldPlanningSession {
    planner_with_drama(false)
}

pub(super) fn planner_with_drama(enabled: bool) -> WorldPlanningSession {
    planner_with_history(enabled, vec![])
}

pub(super) fn planner_with_history(
    enabled: bool,
    transcript: Vec<nekos::domain::turns::TranscriptTurn>,
) -> WorldPlanningSession {
    let mut p = BehaviorConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    crate::typestate::edit_drama(&mut p, |d| {
        d.enabled = enabled;
        d.characterizations.enabled = false;
    });
    let context = CommittedContext {
        session: Session {
            id: "session".into(),
            player_character: "嘉祥".into(),
            last_turn_id: None,
            context_revision: 0,
            scene_id: None,
            parent_session_id: None,
            parent_session_last_turn_id: None,
        },
        current_time: "2026-01-01T00:00:00Z".into(),
        scene_context: String::new(),
        character_canon: String::new(),
        transcript,
    };
    WorldPlanningSession::new(
        WorldState::default(),
        p.drama_designer.unwrap(),
        context,
        String::new(),
        "seed".into(),
    )
    .unwrap()
}

pub(super) fn edit_initial_state(
    planner: &mut WorldPlanningSession,
    edit: impl FnOnce(&mut WorldState),
) {
    let mut state = planner.state().clone();
    edit(&mut state);
    let mut prompts = BehaviorConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    crate::typestate::edit_drama(&mut prompts, |config| {
        config.enabled = state.drama.is_some();
        config.characterizations.enabled = false;
    });
    *planner = WorldPlanningSession::new(
        state,
        prompts.drama_designer.unwrap(),
        planner.context().clone(),
        String::new(),
        "seed".into(),
    )
    .unwrap();
}
