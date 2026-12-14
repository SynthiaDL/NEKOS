use super::*;
use crate::components::test_config;
use crate::components::writing::TurnDraft;
use nekos_contracts::persistence::Session;

fn context() -> StoryContext {
    StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: None,
            context_revision: 0,
        },
        current_time: "2026-09-03T12:01:00+09:00".into(),
        scene_context: "店内很安静。".into(),
        transcript: Vec::new(),
    }
}

#[test]
fn request_builders_require_matching_stage_config() {
    let draft_cfg = test_config::draft();
    let revision_cfg = test_config::revision();
    let candidate = TurnDraft::new(5, "巧克力：欢迎回来！".into())
        .check("嘉祥")
        .unwrap();

    let draft_in =
        writer_draft_input(&context(), "嘉祥：早安。", "", None, &draft_cfg).unwrap();
    assert!(draft_in.contains("DRAFT_TASK"));
    assert!(writer_draft_input(&context(), "嘉祥：早安。", "", None, &revision_cfg).is_err());

    let rev_turn = writer_revision_turn_input(
        &context(),
        "嘉祥：早安。",
        &candidate,
        "调整语气。",
        "",
        None,
        &revision_cfg,
    )
    .unwrap();
    assert!(rev_turn.contains("REVISION_INTRO"));
    assert!(
        writer_revision_turn_input(
            &context(),
            "嘉祥：早安。",
            &candidate,
            "调整语气。",
            "",
            None,
            &draft_cfg,
        )
        .is_err()
    );

    let rev_cont =
        writer_revision_continuation_input("调整语气。", None, &revision_cfg).unwrap();
    assert!(rev_cont.contains("CONTINUATION_INTRO"));
    assert!(writer_revision_continuation_input("调整语气。", None, &draft_cfg).is_err());
}
