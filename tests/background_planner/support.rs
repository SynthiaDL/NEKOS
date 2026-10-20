use nekos::{
    components::planning::BackgroundPlanner,
    contracts::persistence::Session,
    domain::{turns::ContextDraft, world::WorldState},
    prompt_config::PromptConfig,
};

pub(super) fn planner() -> BackgroundPlanner {
    planner_with_drama(false)
}

pub(super) fn planner_with_drama(enabled: bool) -> BackgroundPlanner {
    planner_with_history(enabled, vec![])
}

pub(super) fn planner_with_history(
    enabled: bool,
    transcript: Vec<nekos::domain::turns::TranscriptTurn>,
) -> BackgroundPlanner {
    let mut p = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    p.drama_designer.as_mut().unwrap().enabled = enabled;
    p.drama_designer.as_mut().unwrap().characterizations.enabled = false;
    let context = ContextDraft {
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
    BackgroundPlanner::new(
        WorldState::default(),
        (p.drama_designer.unwrap())
            .into_validated(&(p.planner.unwrap().characters))
            .unwrap(),
        context,
        String::new(),
        "seed".into(),
    )
    .unwrap()
}
