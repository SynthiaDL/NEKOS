use crate::{
    Result,
    components::review::{
        client::WriterOutput,
        inputs::{
            anchored_transcript_input, context_cache_prefix, recent_transcript_input,
            writer_context_cache_prefix,
        },
    },
    domain::turns::ContextDraft,
    inference::{
        Authority, ContextKind, LogicalContext,
        types::{CallInput, ModelContent},
    },
    prompt_config::{PromptConfig, render_player_character},
};
pub(crate) struct ReviewTurn<'a> {
    pub(crate) context: &'a ContextDraft,
    pub(crate) input: &'a str,
    pub(crate) request_id: &'a str,
    pub(crate) attempt_id: &'a str,
    pub(crate) writer_instructions: String,
    pub(crate) corrector_instructions: String,
    pub(crate) verification_instructions: String,
    pub(crate) committed_boundary: usize,
    pub(crate) boundary: String,
    pub(crate) corrector_cache_prefix: String,
    pub(crate) corrector_committed_history: String,
    pub(crate) recent_history: String,
}
impl ReviewTurn<'_> {
    pub(crate) fn writer_context(&self, history: &[ModelContent], input: &str) -> LogicalContext {
        LogicalContext {
            input_binding: crate::inference::InputBinding::Whole,
            authority: Some(logical_authority(
                self.context,
                self.attempt_id,
                self.request_id,
                "writer",
                true,
                0,
            )),
            kind: ContextKind::History,
            fixed: vec![ModelContent::user_text(writer_context_cache_prefix(
                self.context,
            ))],
            history: history.to_vec(),
            input: input.into(),
        }
    }
    pub(crate) fn full_snapshot(
        &self,
        lane: &str,
        window_turns: usize,
        input: CallInput,
    ) -> LogicalContext {
        LogicalContext {
            input_binding: crate::inference::InputBinding::Whole,
            authority: Some(logical_authority(
                self.context,
                self.attempt_id,
                self.request_id,
                lane,
                true,
                window_turns,
            )),
            kind: ContextKind::Snapshot,
            fixed: vec![ModelContent::user_text(&self.corrector_cache_prefix)],
            history: vec![ModelContent::user_text(&self.corrector_committed_history)],
            input,
        }
    }
    pub(crate) fn recognizer(&self, window_turns: usize) -> super::balance::Recognizer<'_> {
        super::balance::Recognizer {
            context: self.context,
            instructions: &self.corrector_instructions,
            request_id: self.request_id,
            attempt_id: self.attempt_id,
            cache_prefix: &self.corrector_cache_prefix,
            recent_history: &self.recent_history,
            window_turns,
        }
    }
}
impl<'a> ReviewTurn<'a> {
    pub(crate) fn new(
        context: &'a ContextDraft,
        input: &'a str,
        request_id: &'a str,
        attempt_id: &'a str,
        root_session_id: &str,
        prompts: &PromptConfig,
    ) -> ReviewTurn<'a> {
        let player = &context.session.player_character;
        let boundary = format!(
            "{}:{}",
            root_session_id,
            context.session.last_turn_id.as_deref().unwrap_or("initial")
        );
        let committed_boundary = context.transcript.len();
        ReviewTurn {
            context,
            input,
            request_id,
            attempt_id,
            committed_boundary,
            boundary,
            writer_instructions: render_player_character(&prompts.writer.instructions, player),
            corrector_instructions: render_player_character(
                &prompts.corrector.instructions,
                player,
            ),
            verification_instructions: render_player_character(
                &prompts.corrector.verification,
                player,
            ),
            corrector_cache_prefix: context_cache_prefix(context),
            corrector_committed_history: anchored_transcript_input(context, committed_boundary),
            recent_history: recent_transcript_input(
                context,
                prompts.corrector.sliding_window_turns,
            ),
        }
    }
}

pub(crate) fn logical_authority(
    context: &ContextDraft,
    attempt_id: &str,
    request_id: &str,
    lane: &str,
    full_context: bool,
    sliding_window_turns: usize,
) -> Authority {
    let start = if full_context {
        0
    } else {
        context
            .transcript
            .len()
            .saturating_sub(sliding_window_turns)
    };
    Authority {
        session_id: context.session.id.clone(),
        attempt_id: Some(attempt_id.into()),
        request_id: request_id.into(),
        lane: lane.into(),
        parent_turn_id: context.session.last_turn_id.clone(),
        context_revision: context.session.context_revision,
        committed_turn_ids: context.transcript[start..]
            .iter()
            .map(|e| e.turn.id.clone())
            .collect(),
    }
}

pub(crate) fn writer_response<T: serde::Serialize>(
    output: &WriterOutput<T>,
    preserve_revision_thought_signature: bool,
) -> Result<ModelContent> {
    let response = match &output.context {
        Some(response) => response.clone(),
        None => ModelContent::model_text(serde_json::to_string(&output.value)?),
    };
    Ok(if preserve_revision_thought_signature {
        response
    } else {
        response.without_thought_signatures()
    })
}
