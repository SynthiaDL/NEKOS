//! Writer request construction for workflows and explicit component replay.
use crate::components::context::StoryContext;
use crate::components::writing::CheckedTurnDraft;
use crate::components::writing::config::CheckedWritingConfig;
use crate::components::writing::inputs::TurnTiming;

pub fn writer_draft_input(
    context: &StoryContext,
    user_input: &str,
    world: &str,
    timing: Option<TurnTiming<'_>>,
    config: &CheckedWritingConfig,
) -> String {
    let mut text = crate::components::writing::inputs::render_writer_turn_input_with_timing(
        context, user_input, timing,
    );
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
    timing: Option<TurnTiming<'_>>,
    config: &CheckedWritingConfig,
) -> String {
    let mut text = crate::components::writing::inputs::render_writer_revision_context(
        context, user_input, timing,
    );
    text.push_str(world);
    crate::components::writing::inputs::append_writer_revision_section(
        &mut text, candidate, repair,
    );
    append_turn_reminder(&mut text, config);
    text
}

pub fn writer_revision_continuation_input(
    repair: &str,
    updated_world: Option<&str>,
    config: &CheckedWritingConfig,
) -> String {
    let mut text = String::new();
    if let Some(world) = updated_world {
        let trimmed = world.trim_start_matches('\n');
        if !trimmed.is_empty() {
            text.push_str(trimmed);
        }
    }
    crate::components::writing::inputs::append_writer_revision_continuation(&mut text, repair);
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
