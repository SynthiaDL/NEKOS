//! Prompt rendering for narrative generation, auditing and proposal feedback.
use crate::Result;
use crate::components::context::append_transcript;
use crate::components::planning::proposals::ProposalFeedbackView;
use std::fmt::Write as _;

use crate::components::context::StoryContext;
use crate::components::writing::CheckedTurnDraft;

fn append_section(output: &mut String, section: &str) {
    let trimmed = section.trim_start_matches('\n');
    if trimmed.is_empty() {
        return;
    }
    if !output.is_empty() {
        if !output.ends_with('\n') {
            output.push('\n');
        }
        output.push('\n');
    }
    output.push_str(trimmed);
}

pub fn review_context_input(
    context: &StoryContext,
    after: usize,
    user_input: &str,
    world: &str,
) -> String {
    let mut output = String::new();
    if after < context.transcript.len() {
        output.push_str("## 缓存锚点后的对话记录\n");
        append_transcript(&mut output, &context.transcript[after..]);
    }
    append_section(&mut output, world);
    let tail = format!(
        "## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}",
        context.current_time, user_input
    );
    append_section(&mut output, &tail);
    output
}

pub fn review_shared_input(
    context: &StoryContext,
    after: usize,
    user_input: &str,
    draft: &CheckedTurnDraft,
    world: &str,
) -> String {
    let mut output = String::new();
    if after < context.transcript.len() {
        output.push_str("## 缓存锚点后的对话记录\n");
        append_transcript(&mut output, &context.transcript[after..]);
    }
    append_section(&mut output, world);
    append_section(&mut output, &review_candidate_input(context, user_input, draft));
    output
}

pub fn review_candidate_input(
    context: &StoryContext,
    user_input: &str,
    draft: &CheckedTurnDraft,
) -> String {
    let mut output = String::new();
    let draft = draft.to_prompt_json();
    let _ = write!(
        output,
        "## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}\n\n## Writer 候选\n\n<draft>\n{draft}\n</draft>",
        context.current_time, user_input
    );
    output
}

pub fn verification_repair_instructions(original: &str, review: &str) -> String {
    format!(
        "上一版修订未通过终验。以当前待修订稿为准，处理最新终验指出的实质残留，并保持已经解决的原始要求不回退。\n\n## 原始修复要求\n\n{original}\n\n## 最新终验残留\n\n{}",
        review.trim()
    )
}

pub fn verification_input(
    repair_instructions: &str,
    original: &CheckedTurnDraft,
    previous: &CheckedTurnDraft,
    revised: &CheckedTurnDraft,
) -> String {
    let original_json = original.to_prompt_json();
    let revised_json = revised.to_prompt_json();
    if previous.narrative == original.narrative {
        format!(
            "## 原修复说明\n\n{repair_instructions}\n\n## 最初 Writer 候选\n\n<original_draft>\n{original_json}\n</original_draft>\n\n## 修订稿\n\n<draft>\n{revised_json}\n</draft>"
        )
    } else {
        let previous_json = previous.to_prompt_json();
        format!(
            "## 原修复说明\n\n{repair_instructions}\n\n## 最初 Writer 候选\n\n<original_draft>\n{original_json}\n</original_draft>\n\n## 本轮返修前稿\n\n<previous_draft>\n{previous_json}\n</previous_draft>\n\n## 修订稿\n\n<draft>\n{revised_json}\n</draft>"
        )
    }
}

/// Review's authoritative world projection (without timing contract, which is continuity-only).
pub fn render_world_input(
    state: Option<&crate::components::planning::ReviewView<'_>>,
) -> Result<String> {
    match state {
        Some(view) => Ok(format!(
            "\n\n## 世界状态（background 是已结算事实；已提交对话历史与终稿证据是已发生事件的权威依据；drama 中方向、selected_payoff 以及 relationship_characterization 都是创作取向，不是事实或玩家承诺。方向退出不证明互动、愿望或承诺已结束。独立关系取向不要求换人、转移活动或对方配合，不能用它证明终稿已经落实。离屏事实不得因此让玩家或角色全知）\n{}",
            serde_json::to_string(view)?
        )),
        None => Ok(String::new()),
    }
}

/// Timing contract scoped strictly to continuity audits (`continuity_reality` and `revision_continuity`).
pub fn render_continuity_timing_input(
    timing: Option<&crate::components::planning::output::TimingContract>,
) -> String {
    timing.map_or_else(String::new, |t| {
        format!(
            "\n\n## 本轮计时契约\n上一提交时间：{}。Planner 已结算至：{}。正文计时起点（narrative_start_time）：{}。此前的跳时及活动已结算，不重复计入 elapsed_minutes。连续性审校仅返回正文新增过程的分钟数，修订也使用同一起点。",
            t.previous_time(),
            t.narrative_start(),
            t.narrative_start()
        )
    })
}

/// Explicit review feedback supplied after applying tentative changes; omitted when both catalog and rejections are empty.
pub fn proposal_feedback_input(feedback: &ProposalFeedbackView<'_>) -> String {
    if feedback.is_empty() {
        return String::new();
    }
    format!(
        "\n\n## 创作提案审查引用与否决反馈\n{}\n被否决的是创作指令及错误前提，不撤销已发生事实。不得为兑现提案恢复错误前提；允许保留相容内容。",
        serde_json::to_string(feedback).expect("proposal feedback is serializable")
    )
}

#[cfg(test)]
mod tests {
    use super::{review_candidate_input, review_shared_input, verification_input};
    use crate::components::context::StoryContext;
    use crate::components::context::TranscriptTurn;
    use crate::components::writing::TurnDraft;
    use crate::components::{
        context::{context_cache_prefix, recent_transcript_input, render_transcript_prefix},
        review::types::AuditResult,
        writing::inputs::render_writer_turn_input,
    };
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
    fn cache_breakpoint_splits_committed_transcript() {
        let context = context();
        let base = context_cache_prefix(&context);
        let anchored = render_transcript_prefix(&context, 1);
        let prefix = format!(
            "{}{}",
            context_cache_prefix(&context),
            render_transcript_prefix(&context, 1)
        );
        let tail = render_writer_turn_input(&context, "嘉祥：午饭吃什么？");
        assert!(base.contains("店内很安静。"));
        assert!(!base.contains("嘉祥：我回来了。"));
        assert!(anchored.contains("嘉祥：我回来了。"));
        assert_eq!(prefix, format!("{base}{anchored}"));
        assert!(prefix.contains("嘉祥：我回来了。"));
        assert!(!tail.contains("嘉祥：我回来了。"));
        assert!(tail.contains("依系统指令生成下一互动拍"));
        assert!(!tail.contains("不要重置互动焦点"));
    }

    #[test]
    fn verification_compares_original_previous_and_revised_drafts() {
        let original = TurnDraft::new(1, "时雨：时雨和哥哥的单人合照也像画一样呢！".into())
            .check("嘉祥")
            .unwrap();
        let previous = TurnDraft::new(
            2,
            "时雨去玄关拿回手机。时雨：时雨和哥哥的单人合照也像画一样呢！".into(),
        )
        .check("嘉祥")
        .unwrap();
        let revised = TurnDraft::new(
            2,
            "时雨去玄关拿回手机。时雨：大家都拍得特别可爱呢！".into(),
        )
        .check("嘉祥")
        .unwrap();

        let input = verification_input("只修复手机位置。", &original, &previous, &revised);

        assert!(input.contains("## 最初 Writer 候选"));
        assert!(input.contains("时雨和哥哥的单人合照也像画一样呢"));
        assert!(input.contains("## 本轮返修前稿"));
        assert!(input.contains("## 修订稿"));
        assert!(!input.contains("elapsed_minutes"));
        assert!(!input.contains("终验任务"));
        assert!(input.contains("大家都拍得特别可爱呢"));

        let round1 = verification_input("只修复手机位置。", &original, &original, &revised);
        assert!(round1.contains("## 最初 Writer 候选"));
        assert!(!round1.contains("## 本轮返修前稿"));
        assert!(!round1.contains("<previous_draft>"));
        assert!(round1.contains("## 修订稿"));
    }

    #[test]
    fn repair_contract_is_present_once_in_initial_and_followup_requests() {
        let context = context();
        let draft = TurnDraft::new(1, "时雨：合照很好看！".into())
            .check("嘉祥")
            .unwrap();
        let audit = AuditResult {
            proposal_rejections: Vec::new(),

            requires_revision: true,
            review: "补足拿回手机的动作，保留合照笑点。".into(),
            elapsed_minutes: None,
        };
        let original = crate::components::review::requirements::RepairRequirements::new(
            vec![
                crate::components::review::requirements::Finding::from_audit(
                    "continuity_reality",
                    crate::components::review::protocol::ReviewResult::<AuditResult>::new(
                        audit.clone(),
                    )
                    .check(&crate::components::planning::proposals::ProposalCatalog::new(vec![]))
                    .unwrap(),
                ),
            ],
            vec![],
            &[],
        )
        .unwrap()
        .repair();
        let followup = super::verification_repair_instructions(&original, "手机仍在玄关。");
        for instructions in [&original, &followup] {
            let request = crate::components::writing::inputs::writer_revision_input(
                &context,
                "嘉祥：看看照片。",
                &draft,
                instructions,
            );
            assert_eq!(request.matches("执行范围受控的返修").count(), 1);
            assert_eq!(request.matches("态度与情绪强度、关系指向、笑点").count(), 1);
            assert!(request.contains(&audit.review));
            assert!(request.contains(&draft.narrative));
        }
        assert!(followup.contains("手机仍在玄关。"));
        assert!(followup.contains("保持已经解决的原始要求不回退"));
    }

    #[test]
    fn review_sees_full_context_and_candidate() {
        let context = context();
        let prefix = format!(
            "{}{}",
            context_cache_prefix(&context),
            render_transcript_prefix(&context, 1)
        );
        let input = review_shared_input(
            &context,
            1,
            "嘉祥：午饭吃什么？",
            &TurnDraft::new(1, "巧克力：蛋糕！".into())
                .check("嘉祥")
                .unwrap(),
            "\n\n## 世界状态\n{}",
        );
        assert!(prefix.contains("嘉祥：我回来了。"));
        assert!(!input.contains("嘉祥：我回来了。"));
        assert!(!input.contains("## 缓存锚点后的对话记录"));
        assert!(input.contains("巧克力：蛋糕！"));
        assert!(input.find("## 世界状态").unwrap() < input.find("## 当前时间").unwrap());
        assert!(input.find("## 当前时间").unwrap() < input.find("## Writer 候选").unwrap());

        let with_tail = review_shared_input(
            &context,
            0,
            "嘉祥：午饭吃什么？",
            &TurnDraft::new(1, "巧克力：蛋糕！".into())
                .check("嘉祥")
                .unwrap(),
            "\n\n## 世界状态\n{}",
        );
        assert!(with_tail.starts_with("## 缓存锚点后的对话记录\n"));
        assert!(with_tail.contains("嘉祥：我回来了。"));
    }

    #[test]
    fn recent_review_context_uses_only_requested_turns() {
        let mut context = context();
        let mut older = context.transcript[0].clone();
        older.turn.id = "turn-0".into();
        older.turn.user_input = "嘉祥：更早的记录。".into();
        context.transcript.insert(0, older);

        let recent = recent_transcript_input(&context, 1);
        let candidate = review_candidate_input(
            &context,
            "嘉祥：午饭吃什么？",
            &TurnDraft::new(1, "巧克力：蛋糕！".into())
                .check("嘉祥")
                .unwrap(),
        );

        assert!(!recent.contains("更早的记录"));
        assert!(recent.contains("嘉祥：我回来了。"));
        assert!(!recent.contains("巧克力：蛋糕！"));
        assert!(candidate.contains("巧克力：蛋糕！"));
    }
}
