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
#[path = "inputs_tests.rs"]
mod tests;
