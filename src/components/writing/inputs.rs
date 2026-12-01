//! Writer draft and revision input rendering.
use crate::components::context::StoryContext;
use crate::components::writing::CheckedTurnDraft;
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

pub fn render_writer_turn_input(context: &StoryContext, user_input: &str) -> String {
    render_writer_turn_input_with_timing(context, user_input, None)
}

pub fn render_writer_turn_input_with_timing(
    context: &StoryContext,
    user_input: &str,
    timing: Option<TurnTiming<'_>>,
) -> String {
    format!(
        "## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}\n\n## 任务\n\n依系统指令生成下一互动拍。",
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

const REVISION_RULES: &str = "解决修复说明指出的问题，并允许为自然整合修复而改写相邻句段、调整句序或段落结构。不得无关地新增、删除或实质改变原稿中的事实与动作、人物意图和判断、态度与情绪强度、关系指向、笑点、个性化表现及必要结果；但不要求逐句或逐字复原，语义与人物功能等价的换词、概括、重组和衔接调整不算改坏。为彻底消除被指出的同一问题模式，可以删除、合并或重写直接相关的完整句段。修复说明仅作纠错约束，不得直接照抄其中的审查术语、公文措辞或后台汇报句式，也不得让人物生硬播报“事实说明”式的机械圆场台词；若修复说明提及离屏后台去向或门后未见活动作为纠错依据，严禁将当前现场无法感知的离屏信息写进前台旁白或台词，改为用前台可见动作自然衔接或直接删去冲突句。返回连贯自然的完整修订结果。";

pub fn append_writer_revision_section(
    output: &mut String,
    draft: &CheckedTurnDraft,
    instructions: &str,
) {
    let _ = write!(
        output,
        "\n\n## 返修模式\n\n下面是待修订稿和必须执行的修复说明。执行范围受控的返修：{REVISION_RULES}\n\n### 待修订稿\n\n<draft>\n{}\n</draft>\n\n### 修复说明\n\n{instructions}",
        draft.narrative,
    );
}

pub fn append_writer_revision_continuation(output: &mut String, instructions: &str) {
    let prefix = if output.is_empty() { "" } else { "\n\n" };
    let _ = write!(
        output,
        "{prefix}## 返修模式\n\n针对你上一轮刚输出的待修订稿，按下方修复说明执行范围受控的返修：{REVISION_RULES}\n\n### 修复说明\n\n{instructions}"
    );
}

pub fn writer_revision_input(
    context: &StoryContext,
    user_input: &str,
    draft: &CheckedTurnDraft,
    instructions: &str,
) -> String {
    let mut output = render_writer_revision_context(context, user_input, None);
    append_writer_revision_section(&mut output, draft, instructions);
    output
}

/// Project world facts and directions into the Writer's visible input contract.
pub fn render_world_input(world: crate::components::planning::WritingView<'_>) -> crate::Result<String> {
    #[derive(serde::Serialize)]
    struct WriterView<'a> {
        #[serde(flatten)]
        world: crate::components::planning::WritingView<'a>,
        boundary: &'static str,
    }
    let value = WriterView {
        world,
        boundary: "未选人物仍可参与。后台变化已发生，仅可感知部分能进入正文；不重新表演离屏经过。先承接玩家，不代替玩家决定。不捏造未确立事实，冲突时事实与玩家边界优先。没有背景更新不表示人物冻结。创作方向结束不取消事实与承诺。",
    };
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
        );
        assert_eq!(request.matches("执行范围受控的返修").count(), 1);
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
