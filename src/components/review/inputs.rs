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
#[path = "inputs_tests.rs"]
mod tests;
