use nekos::components::context::{StoryContext, TranscriptTurn};
use nekos::components::planning::WorldPlanningSession;
use nekos::components::planning::state::PlanningState;
use nekos_contracts::persistence::{ArchivedTurn, Session};

/// Ordinary recognition baseline: relationship recognition is independently disabled.
fn isolated_ordinary_settings(
    enabled: bool,
) -> &'static nekos::components::planning::config::CheckedPlanningConfig {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    static ENABLED: std::sync::OnceLock<
        nekos::components::planning::config::CheckedPlanningConfig,
    > = std::sync::OnceLock::new();
    static DISABLED: std::sync::OnceLock<
        nekos::components::planning::config::CheckedPlanningConfig,
    > = std::sync::OnceLock::new();
    let owner = if enabled { &ENABLED } else { &DISABLED };
    owner.get_or_init(|| {
        let mut p =
            crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture)
                .unwrap();
        p.planner.as_mut().unwrap().relationships.enabled = false;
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

pub(super) fn story_context(
    last_turn_id: Option<String>,
    transcript: Vec<TranscriptTurn>,
) -> StoryContext {
    StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "嘉祥".into(),
            last_turn_id,
            context_revision: 0,
            scene_id: None,
            fork_origin: None,
        },
        current_time: "2026-01-01T00:00:00Z".into(),
        scene_context: String::new(),
        transcript,
    }
}

pub(super) fn context_with_turns(turns: usize) -> StoryContext {
    let transcript = (1..=turns)
        .map(|n| TranscriptTurn {
            turn: ArchivedTurn {
                id: format!("t{n}"),
                session_id: "session".into(),
                parent_turn_id: None,
                request_id: format!("r{n}"),
                turn_sequence: u64::try_from(n).unwrap(),
                user_input: String::new(),
                end_time: "2026-01-01T00:00:00Z".into(),
            },
            narrative: "committed fact".into(),
        })
        .collect();
    story_context((turns > 0).then(|| format!("t{turns}")), transcript)
}

pub(super) fn planner_with_history(
    enabled: bool,
    transcript: Vec<TranscriptTurn>,
) -> WorldPlanningSession<'static> {
    WorldPlanningSession::new(
        nekos::components::planning::state::CheckedPlanningState::initial(),
        isolated_ordinary_settings(enabled),
        story_context(None, transcript),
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
    let settings = isolated_ordinary_settings(state.drama.is_some());
    *planner = WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(state)
            .check()
            .unwrap(),
        settings,
        planner.context().clone(),
        String::new(),
        "seed".into(),
    )
    .unwrap();
}
