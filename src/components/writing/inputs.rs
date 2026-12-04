//! Writer draft and revision input rendering.
use crate::components::context::StoryContext;
use crate::components::writing::{CheckedTurnDraft, config::RevisionPrompts};
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnTiming<'a> {
    pub previous_time: &'a str,
    pub narrative_start: &'a str,
}

pub fn render_current_time(context: &StoryContext, timing: Option<TurnTiming<'_>>) -> String {
    match timing {
        Some(TurnTiming {
            previous_time,
            narrative_start,
        }) if previous_time != narrative_start => {
            format!("{narrative_start}（由 {previous_time} 跳时至此）")
        }
        Some(TurnTiming {
            narrative_start, ..
        }) => narrative_start.to_owned(),
        None => context.current_time.clone(),
    }
}

pub fn render_writer_turn_input(
    context: &StoryContext,
    user_input: &str,
    draft_task: &str,
) -> String {
    render_writer_turn_input_with_timing(context, user_input, None, draft_task)
}

pub fn render_writer_turn_input_with_timing(
    context: &StoryContext,
    user_input: &str,
    timing: Option<TurnTiming<'_>>,
    draft_task: &str,
) -> String {
    format!(
        "## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}\n\n## 任务\n\n{draft_task}",
        render_current_time(context, timing),
        user_input
    )
}

pub fn render_writer_revision_context(
    context: &StoryContext,
    user_input: &str,
    timing: Option<TurnTiming<'_>>,
) -> String {
    format!(
        "## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}",
        render_current_time(context, timing),
        user_input
    )
}

pub fn append_writer_revision_section(
    output: &mut String,
    draft: &CheckedTurnDraft,
    instructions: &str,
    prompts: &RevisionPrompts,
) {
    let _ = write!(
        output,
        "\n\n## 返修模式\n\n{}{}\n\n### 待修订稿\n\n<draft>\n{}\n</draft>\n\n### 修复说明\n\n{instructions}",
        prompts.section_intro, prompts.rules, draft.narrative,
    );
}

pub fn append_writer_revision_continuation(
    output: &mut String,
    instructions: &str,
    prompts: &RevisionPrompts,
) {
    let prefix = if output.is_empty() { "" } else { "\n\n" };
    let _ = write!(
        output,
        "{prefix}## 返修模式\n\n{}{}\n\n### 修复说明\n\n{instructions}",
        prompts.continuation_intro, prompts.rules,
    );
}

pub fn writer_revision_input(
    context: &StoryContext,
    user_input: &str,
    draft: &CheckedTurnDraft,
    instructions: &str,
    prompts: &RevisionPrompts,
) -> String {
    let mut output = render_writer_revision_context(context, user_input, None);
    append_writer_revision_section(&mut output, draft, instructions, prompts);
    output
}

/// Project world facts and directions into the Writer's visible input contract.
pub fn render_world_input(
    world: crate::components::planning::WritingView<'_>,
    boundary: &str,
) -> crate::Result<String> {
    #[derive(serde::Serialize)]
    struct WriterView<'a, 'b> {
        #[serde(flatten)]
        world: crate::components::planning::WritingView<'a>,
        boundary: &'b str,
    }
    let value = WriterView { world, boundary };
    Ok(format!(
        "\n\n## 后台已发生的可感知变化与本轮创作取向\n{}",
        serde_json::to_string(&value)?
    ))
}

#[cfg(test)]
mod tests {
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
        let parsed = crate::components::writing::config::file::WritingConfigFile::parse(
            include_str!("../../../writing.toml"),
        )
        .unwrap();
        let draft_config = parsed.draft(std::path::Path::new(".")).unwrap();
        let revision_config = parsed.revision(std::path::Path::new(".")).unwrap();
        let prompts = revision_config.revision_prompts().unwrap();

        let draft_turn = render_writer_turn_input(
            &context(),
            "嘉祥：看看照片。",
            draft_config.draft_task().unwrap(),
        );
        assert_eq!(
            draft_turn,
            "## 当前时间\n\n2026-09-03T12:01:00+09:00\n\n## 本轮用户输入\n\n嘉祥：看看照片。\n\n## 任务\n\n依系统指令生成下一互动拍。"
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
        assert_eq!(request.matches("执行范围受控的返修").count(), 1);
        assert!(request.contains(
            "下面是待修订稿和必须执行的修复说明。执行范围受控的返修：解决修复说明指出的问题"
        ));
        assert!(request.contains("态度与情绪强度、关系指向、笑点"));
        assert!(request.contains("严禁将当前现场无法感知的离屏信息写进前台旁白或台词"));
        assert!(request.contains("机械圆场台词"));
        assert!(request.contains(&format!("<draft>\n{}\n</draft>", draft.narrative)));
        assert!(!request.contains("\"narrative\":"));
        assert!(!request.contains("\\n"));
        assert!(!request.contains("\\\""));
        assert!(request.contains("补足拿回手机的动作，保留合照笑点。"));
        assert!(!request.contains("elapsed_minutes"));
        assert!(!request.contains("依系统指令生成下一互动拍"));

        let mut continuation = String::new();
        append_writer_revision_continuation(&mut continuation, "保留合照笑点。", prompts);
        assert!(continuation.starts_with(
            "## 返修模式\n\n针对你上一轮刚输出的待修订稿，按下方修复说明执行范围受控的返修：解决修复说明指出的问题"
        ));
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
}
