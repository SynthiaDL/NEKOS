use super::*;
use crate::components::context::TranscriptTurn;
use nekos_contracts::persistence::ArchivedTurn;
use nekos_contracts::persistence::Session;
fn context() -> StoryContext {
    StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("turn-1".into()),
            context_revision: 0,
        },
        current_time: "2026-09-03T12:01:00+09:00".into(),
        scene_context: "店内很安静。".into(),
        transcript: vec![TranscriptTurn {
            turn: ArchivedTurn {
                id: "turn-1".into(),
                session_id: "session".into(),
                parent_turn_id: None,
                request_id: "request-1".into(),
                turn_sequence: 1,
                user_input: "嘉祥：我回来了。".into(),
                end_time: "2026-09-03T12:01:00+09:00".into(),
            },
            narrative: "巧克力：主人，欢迎回来！".into(),
        }],
    }
}

#[test]
fn revision_contract_preserves_candidate_and_repair_without_clock_ownership() {
    let draft_config = crate::components::test_config::draft();
    let revision_config = crate::components::test_config::revision();
    let prompts = revision_config.revision_prompts().unwrap();

    let draft_turn = render_writer_turn_input(
        &context(),
        "嘉祥：看看照片。",
        draft_config.draft_task().unwrap(),
    );
    assert_eq!(
        draft_turn,
        "## 当前时间\n\n2026-09-03T12:01:00+09:00\n\n## 本轮用户输入\n\n嘉祥：看看照片。\n\n## 任务\n\nDRAFT_TASK"
    );

    let draft = crate::components::writing::TurnDraft::new(
        9,
        "时雨：\"合照\"很好看！\n香草轻轻点头。".into(),
    )
    .check("嘉祥")
    .unwrap();
    let request = writer_revision_input(
        &context(),
        "嘉祥：看看照片。",
        &draft,
        "补足拿回手机的动作，保留合照笑点。",
        prompts,
    );
    assert_eq!(request.matches("REVISION_INTRO").count(), 1);
    assert!(request.contains("REVISION_INTROREVISION_RULES"));
    assert!(!request.contains("CONTINUATION_INTRO"));
    assert!(request.contains(&format!("<draft>\n{}\n</draft>", draft.narrative)));
    assert!(!request.contains("\"narrative\":"));
    assert!(!request.contains("\\n"));
    assert!(!request.contains("\\\""));
    assert!(request.contains("补足拿回手机的动作，保留合照笑点。"));
    assert!(!request.contains("elapsed_minutes"));
    assert!(!request.contains("DRAFT_TASK"));

    let mut continuation = String::new();
    append_writer_revision_continuation(&mut continuation, "保留合照笑点。", prompts);
    assert!(continuation.starts_with("## 返修模式\n\nCONTINUATION_INTROREVISION_RULES"));
    assert!(continuation.ends_with("\n\n### 修复说明\n\n保留合照笑点。"));

    let same_time = render_current_time(
        &context(),
        Some(TurnTiming {
            previous_time: "2026-09-03T12:01:00+09:00",
            narrative_start: "2026-09-03T12:01:00+09:00",
        }),
    );
    assert_eq!(same_time, "2026-09-03T12:01:00+09:00");
    let jumped = render_current_time(
        &context(),
        Some(TurnTiming {
            previous_time: "2026-09-03T12:01:00+09:00",
            narrative_start: "2026-09-03T14:00:00+09:00",
        }),
    );
    assert_eq!(
        jumped,
        "2026-09-03T14:00:00+09:00（由 2026-09-03T12:01:00+09:00 跳时至此）"
    );
}
