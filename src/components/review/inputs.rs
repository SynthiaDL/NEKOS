//! Prompt rendering for narrative generation, auditing and proposal feedback.
use super::config::{ReviewPrompts, VerificationConfig};
use crate::Result;
use crate::components::context::append_transcript;
use crate::components::planning::proposals::{ProposalFeedbackView, RejectionRecord};
use nekos_inference::types::{CallInput, InputPart};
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
    let _ = write!(
        output,
        "## 当前时间\n\n{}\n\n## 本轮用户输入\n\n{}\n\n## Writer 候选\n\n<draft>\n{}\n</draft>",
        context.current_time, user_input, draft.narrative
    );
    output
}

pub fn verification_repair_instructions(
    original: &str,
    review: &str,
    prompts: &ReviewPrompts,
) -> String {
    format!(
        "{}\n\n## 原始修复要求\n\n{original}\n\n## 最新终验残留\n\n{}",
        prompts.verification_followup_intro,
        review.trim()
    )
}

pub fn verification_input(
    repair_instructions: &str,
    original: &CheckedTurnDraft,
    previous: &CheckedTurnDraft,
    revised: &CheckedTurnDraft,
) -> String {
    let original_text = &original.narrative;
    let revised_text = &revised.narrative;
    if previous.narrative == original.narrative {
        format!(
            "## 原修复说明\n\n{repair_instructions}\n\n## 最初 Writer 候选\n\n<original_draft>\n{original_text}\n</original_draft>\n\n## 修订稿\n\n<draft>\n{revised_text}\n</draft>"
        )
    } else {
        let previous_text = &previous.narrative;
        format!(
            "## 原修复说明\n\n{repair_instructions}\n\n## 最初 Writer 候选\n\n<original_draft>\n{original_text}\n</original_draft>\n\n## 本轮返修前稿\n\n<previous_draft>\n{previous_text}\n</previous_draft>\n\n## 修订稿\n\n<draft>\n{revised_text}\n</draft>"
        )
    }
}

/// Review's authoritative world projection (without timing contract, which is continuity-only).
pub fn render_world_input(
    state: Option<&crate::components::planning::ReviewView<'_>>,
    prompts: &ReviewPrompts,
) -> Result<String> {
    match state {
        Some(view) => Ok(format!(
            "\n\n## 世界状态（{}）\n{}",
            prompts.world_header_note,
            serde_json::to_string(view)?
        )),
        None => Ok(String::new()),
    }
}

/// Timing contract scoped strictly to continuity audits (`continuity_provenance` and `revision_continuity`).
pub fn render_continuity_timing_input(
    timing: Option<&crate::components::planning::output::TimingContract>,
    prompts: &ReviewPrompts,
) -> String {
    timing.map_or_else(String::new, |t| {
        format!(
            "\n\n## 本轮计时契约\n上一提交时间：{}；已结算/正文起点：{}（{}）。",
            t.previous_time(),
            t.narrative_start(),
            prompts.continuity_timing_note,
        )
    })
}

#[derive(Clone, Copy)]
pub struct VerificationCallInput<'a> {
    pub context: &'a StoryContext,
    pub user_input: &'a str,
    pub world_context_text: &'a str,
    pub repair_instructions: &'a str,
    pub original: &'a CheckedTurnDraft,
    pub previous: &'a CheckedTurnDraft,
    pub revised: &'a CheckedTurnDraft,
}

pub fn verification_call_input(
    config: &VerificationConfig,
    input: VerificationCallInput<'_>,
) -> CallInput {
    let shared = review_context_input(
        input.context,
        input.context.transcript.len(),
        input.user_input,
        input.world_context_text,
    );
    let mut verification_tail = verification_input(
        input.repair_instructions,
        input.original,
        input.previous,
        input.revised,
    );
    if !config.task_instructions.trim().is_empty() {
        verification_tail.push_str("\n\n");
        verification_tail.push_str(&crate::components::prompt::render_player_character(
            &config.task_instructions,
            &input.context.session.player_character,
        ));
    }
    CallInput::Parts(vec![
        InputPart::cached(shared),
        InputPart::text(verification_tail),
    ])
}

/// Writer-facing rejection requirements omit internal `proposal_ref`, `sources`, `original`, and verification wording.
pub fn writer_rejection_requirements(
    records: &[RejectionRecord],
    prompts: &ReviewPrompts,
) -> String {
    if records.is_empty() {
        return String::new();
    }
    format!(
        "\n{}\n{}",
        prompts.writer_rejection_requirements_intro,
        serde_json::to_string(
            &crate::components::planning::proposals::writer_rejection_requirements_input(records)
        )
        .expect("feedback is serializable")
    )
}

/// Verification-facing rejection requirements retain `proposal_ref` and verification wording while omitting `sources` and `original`.
pub fn verification_rejection_requirements(
    records: &[RejectionRecord],
    prompts: &ReviewPrompts,
) -> String {
    if records.is_empty() {
        return String::new();
    }
    format!(
        "\n{}\n{}",
        prompts.rejection_requirements_intro,
        serde_json::to_string(
            &crate::components::planning::proposals::review_feedback_input(records)
        )
        .expect("feedback is serializable")
    )
}

/// Explicit review feedback supplied after applying tentative changes; omitted when both catalog and rejections are empty.
pub fn proposal_feedback_input(
    feedback: &ProposalFeedbackView<'_>,
    prompts: &ReviewPrompts,
) -> String {
    if feedback.is_empty() {
        return String::new();
    }
    format!(
        "\n\n## 创作提案审查引用与否决反馈\n{}\n{}",
        serde_json::to_string(feedback).expect("proposal feedback is serializable"),
        prompts.proposal_feedback_note,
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
        review::{
            client::AuditTask,
            types::{AuditResult, AuditResultData},
        },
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
        let draft_config = crate::components::writing::config::file::WritingConfigFile::parse(
            include_str!("../../../writing.toml"),
        )
        .unwrap()
        .draft(std::path::Path::new("."))
        .unwrap();
        let tail = render_writer_turn_input(
            &context,
            "嘉祥：午饭吃什么？",
            draft_config.draft_task().unwrap(),
        );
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
        let original = TurnDraft::new(
            1,
            "时雨：时雨和哥哥的\"单人合照\"也像画一样呢！\n香草微微偏头。".into(),
        )
        .check("嘉祥")
        .unwrap();
        let previous = TurnDraft::new(
            2,
            "时雨去玄关拿回手机。\n时雨：时雨和哥哥的单人合照也像画一样呢！".into(),
        )
        .check("嘉祥")
        .unwrap();
        let revised = TurnDraft::new(
            2,
            "时雨去玄关拿回手机。\n时雨：大家都拍得特别可爱呢！".into(),
        )
        .check("嘉祥")
        .unwrap();

        let input = verification_input("只修复手机位置。", &original, &previous, &revised);

        assert!(input.contains("## 最初 Writer 候选"));
        assert!(input.contains(&format!("<original_draft>\n{}\n</original_draft>", original.narrative)));
        assert!(input.contains("## 本轮返修前稿"));
        assert!(input.contains(&format!("<previous_draft>\n{}\n</previous_draft>", previous.narrative)));
        assert!(input.contains("## 修订稿"));
        assert!(input.contains(&format!("<draft>\n{}\n</draft>", revised.narrative)));
        assert!(!input.contains("\"narrative\":"));
        assert!(!input.contains("\\n"));
        assert!(!input.contains("\\\""));
        assert!(!input.contains("elapsed_minutes"));
        assert!(!input.contains("终验任务"));

        let round1 = verification_input("只修复手机位置。", &original, &original, &revised);
        assert!(round1.contains("## 最初 Writer 候选"));
        assert!(!round1.contains("## 本轮返修前稿"));
        assert!(!round1.contains("<previous_draft>"));
        assert!(round1.contains("## 修订稿"));
        assert!(round1.contains(&format!("<original_draft>\n{}\n</original_draft>", original.narrative)));
        assert!(round1.contains(&format!("<draft>\n{}\n</draft>", revised.narrative)));
        assert!(!round1.contains("\"narrative\":"));
        assert!(!round1.contains("\\n"));
    }

    #[test]
    fn repair_contract_is_present_once_in_initial_and_followup_requests() {
        let prompts = super::super::config::file::ReviewConfigFile::parse(include_str!(
            "../../../review.toml"
        ))
        .unwrap()
        .resolve(std::path::Path::new("."))
        .unwrap()
        .prompts
        .clone();
        let revision_config = crate::components::writing::config::file::WritingConfigFile::parse(
            include_str!("../../../writing.toml"),
        )
        .unwrap()
        .revision(std::path::Path::new("."))
        .unwrap();
        let revision_prompts = revision_config.revision_prompts().unwrap();
        let context = context();
        let draft = TurnDraft::new(1, "时雨：合照很好看！".into())
            .check("嘉祥")
            .unwrap();
        let audit = AuditResult::new(AuditResultData {
            proposal_rejections: Vec::new(),

            requires_revision: true,
            review: "补足拿回手机的动作，保留合照笑点。".into(),
            elapsed_minutes: None,
        })
        .check(AuditTask::General)
        .unwrap();
        let original = crate::components::review::requirements::RepairRequirements::new(
            vec![
                crate::components::review::requirements::Finding::from_audit(
                    "continuity_provenance",
                    crate::components::review::protocol::ReviewResult::new(audit.clone())
                        .check(&crate::components::planning::proposals::ProposalCatalog::new(
                            vec![],
                        ))
                        .unwrap(),
                ),
            ],
            vec![],
            &[],
        )
        .unwrap()
        .repair(&prompts);
        let followup =
            super::verification_repair_instructions(&original, "手机仍在玄关。", &prompts);
        for instructions in [&original, &followup] {
            let request = crate::components::writing::inputs::writer_revision_input(
                &context,
                "嘉祥：看看照片。",
                &draft,
                instructions,
                revision_prompts,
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
            &TurnDraft::new(1, "巧克力：\"蛋糕\"！\n香草端出茶杯。".into())
                .check("嘉祥")
                .unwrap(),
        );

        assert!(!recent.contains("更早的记录"));
        assert!(recent.contains("嘉祥：我回来了。"));
        assert!(!recent.contains("巧克力：\"蛋糕\"！"));
        assert!(candidate.contains("<draft>\n巧克力：\"蛋糕\"！\n香草端出茶杯。\n</draft>"));
        assert!(!candidate.contains("\"narrative\":"));
        assert!(!candidate.contains("\\n"));
        assert!(!candidate.contains("\\\""));
    }
}
