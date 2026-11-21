//! Writer request construction for workflows and explicit component replay.
use crate::components::context::StoryContext;
use crate::components::writing::CheckedTurnDraft;
use crate::components::writing::config::CheckedWritingConfig;

pub fn writer_draft_input(
    context: &StoryContext,
    user_input: &str,
    world: &str,
    config: &CheckedWritingConfig,
) -> String {
    let mut text =
        crate::components::writing::inputs::render_writer_turn_input(context, user_input);
    text.push_str(world);
    append_turn_reminder(&mut text, config);
    text
}

pub fn writer_revision_turn_input(
    context: &StoryContext,
    user_input: &str,
    candidate: &CheckedTurnDraft,
    repair: &str,
    world: &str,
    config: &CheckedWritingConfig,
) -> String {
    let mut text =
        crate::components::writing::inputs::render_writer_turn_input(context, user_input);
    text.push_str(world);
    crate::components::writing::inputs::append_writer_revision_section(
        &mut text, candidate, repair,
    );
    append_turn_reminder(&mut text, config);
    text
}

pub fn append_turn_reminder(input: &mut String, config: &CheckedWritingConfig) {
    if let Some(reminder) = &config.turn_reminder {
        input.push_str("\n\n");
        input.push_str(reminder.trim_end());
    }
}

pub use super::native_history::{committed_user_message, committed_writer_history};
