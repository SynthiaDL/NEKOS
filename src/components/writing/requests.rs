//! Writer request construction for workflows and explicit component replay.
use crate::components::context::StoryContext;
use crate::components::writing::config::WritingConfig;

pub fn writer_draft_input(
    context: &StoryContext,
    user_input: &str,
    world: &str,
    prompt: &WritingConfig,
) -> String {
    let mut text =
        crate::components::writing::inputs::render_writer_turn_input(context, user_input);
    text.push_str(world);
    append_turn_reminder(&mut text, prompt);
    text
}
pub fn append_turn_reminder(input: &mut String, writer: &WritingConfig) {
    if let Some(reminder) = &writer.turn_reminder {
        input.push_str("\n\n");
        input.push_str(reminder.trim_end());
    }
}

pub use super::writer_context::committed_writer_history;
