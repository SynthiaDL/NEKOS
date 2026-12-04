//! Writer request construction for workflows and explicit component replay.
use crate::components::context::StoryContext;
use crate::components::error::Error as ComponentError;
use crate::components::writing::CheckedTurnDraft;
use crate::components::writing::config::CheckedWritingConfig;
use crate::components::writing::inputs::TurnTiming;

pub fn writer_draft_input(
    context: &StoryContext,
    user_input: &str,
    world: &str,
    timing: Option<TurnTiming<'_>>,
    config: &CheckedWritingConfig,
) -> crate::Result<String> {
    let draft_task = config.draft_task().ok_or_else(|| {
        ComponentError::InvalidConfiguration("draft writing config required".into())
    })?;
    let mut text = crate::components::writing::inputs::render_writer_turn_input_with_timing(
        context, user_input, timing, draft_task,
    );
    text.push_str(world);
    append_turn_reminder(&mut text, config);
    Ok(text)
}

pub fn writer_revision_turn_input(
    context: &StoryContext,
    user_input: &str,
    candidate: &CheckedTurnDraft,
    repair: &str,
    world: &str,
    timing: Option<TurnTiming<'_>>,
    config: &CheckedWritingConfig,
) -> crate::Result<String> {
    let prompts = config.revision_prompts().ok_or_else(|| {
        ComponentError::InvalidConfiguration("revision writing config required".into())
    })?;
    let mut text = crate::components::writing::inputs::render_writer_revision_context(
        context, user_input, timing,
    );
    text.push_str(world);
    crate::components::writing::inputs::append_writer_revision_section(
        &mut text, candidate, repair, prompts,
    );
    append_turn_reminder(&mut text, config);
    Ok(text)
}

pub fn writer_revision_continuation_input(
    repair: &str,
    updated_world: Option<&str>,
    config: &CheckedWritingConfig,
) -> crate::Result<String> {
    let prompts = config.revision_prompts().ok_or_else(|| {
        ComponentError::InvalidConfiguration("revision writing config required".into())
    })?;
    let mut text = String::new();
    if let Some(world) = updated_world {
        let trimmed = world.trim_start_matches('\n');
        if !trimmed.is_empty() {
            text.push_str(trimmed);
        }
    }
    crate::components::writing::inputs::append_writer_revision_continuation(
        &mut text, repair, prompts,
    );
    append_turn_reminder(&mut text, config);
    Ok(text)
}

pub fn append_turn_reminder(input: &mut String, config: &CheckedWritingConfig) {
    if let Some(reminder) = &config.turn_reminder {
        input.push_str("\n\n");
        input.push_str(reminder.trim_end());
    }
}

pub use super::native_history::{committed_user_message, committed_writer_history};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::writing::TurnDraft;
    use crate::components::writing::config::file::WritingConfigFile;
    use nekos_contracts::persistence::Session;

    fn context() -> StoryContext {
        StoryContext {
            session: Session {
                id: "session".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: None,
                context_revision: 0,
            },
            current_time: "2026-09-03T12:01:00+09:00".into(),
            scene_context: "店内很安静。".into(),
            transcript: Vec::new(),
        }
    }

    #[test]
    fn request_builders_require_matching_stage_config() {
        let parsed = WritingConfigFile::parse(include_str!("../../../writing.toml")).unwrap();
        let draft_cfg = parsed.draft(std::path::Path::new(".")).unwrap();
        let revision_cfg = parsed.revision(std::path::Path::new(".")).unwrap();
        let candidate = TurnDraft::new(5, "巧克力：欢迎回来！".into())
            .check("嘉祥")
            .unwrap();

        let draft_in =
            writer_draft_input(&context(), "嘉祥：早安。", "", None, &draft_cfg).unwrap();
        assert!(draft_in.contains("依系统指令生成下一互动拍。"));
        assert!(writer_draft_input(&context(), "嘉祥：早安。", "", None, &revision_cfg).is_err());

        let rev_turn = writer_revision_turn_input(
            &context(),
            "嘉祥：早安。",
            &candidate,
            "调整语气。",
            "",
            None,
            &revision_cfg,
        )
        .unwrap();
        assert!(rev_turn.contains("下面是待修订稿和必须执行的修复说明。执行范围受控的返修："));
        assert!(
            writer_revision_turn_input(
                &context(),
                "嘉祥：早安。",
                &candidate,
                "调整语气。",
                "",
                None,
                &draft_cfg,
            )
            .is_err()
        );

        let rev_cont =
            writer_revision_continuation_input("调整语气。", None, &revision_cfg).unwrap();
        assert!(
            rev_cont.contains("针对你上一轮刚输出的待修订稿，按下方修复说明执行范围受控的返修：")
        );
        assert!(writer_revision_continuation_input("调整语气。", None, &draft_cfg).is_err());
    }
}
