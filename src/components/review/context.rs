use crate::{
    Result,
    components::review::{
        client::WriterOutput,
        inputs::{context_cache_prefix, recent_transcript_input},
    },
    domain::turns::CommittedContext,
    inference::{
        Authority, ContextKind, LogicalContext,
        types::{CallInput, ModelContent},
    },
    prompt_config::{BehaviorConfig, HistorySelection},
};
pub(crate) struct ReviewTurn<'a> {
    pub(crate) context: &'a CommittedContext,
    pub(crate) input: &'a str,
    pub(crate) request_id: &'a str,
    pub(crate) attempt_id: &'a str,
    pub(crate) committed_history_len: usize,
    pub(crate) sampling_key: String,
    pub(crate) corrector_cache_prefix: String,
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
                HistorySelection::Full,
            )),
            kind: ContextKind::History,
            fixed: vec![ModelContent::user_text(context_cache_prefix(self.context))],
            history: history.to_vec(),
            input: input.into(),
        }
    }
    pub(crate) fn snapshot(
        &self,
        lane: &str,
        history: HistorySelection,
        input: CallInput,
    ) -> LogicalContext {
        LogicalContext {
            input_binding: crate::inference::InputBinding::Whole,
            authority: Some(logical_authority(
                self.context,
                self.attempt_id,
                self.request_id,
                lane,
                history,
            )),
            kind: ContextKind::Snapshot,
            fixed: vec![ModelContent::user_text(&self.corrector_cache_prefix)],
            history: vec![ModelContent::user_text(history.render(self.context))],
            input,
        }
    }
    pub(crate) fn recognizer<'a>(
        &'a self,
        window_turns: usize,
        instructions: &'a str,
    ) -> super::balance::BalanceRecognitionContext<'a> {
        super::balance::BalanceRecognitionContext {
            context: self.context,
            instructions,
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
        context: &'a CommittedContext,
        input: &'a str,
        request_id: &'a str,
        attempt_id: &'a str,
        root_session_id: &str,
        prompts: &BehaviorConfig,
    ) -> ReviewTurn<'a> {
        let sampling_key = format!(
            "{}:{}",
            root_session_id,
            context.session.last_turn_id.as_deref().unwrap_or("initial")
        );
        let committed_history_len = context.transcript.len();
        ReviewTurn {
            context,
            input,
            request_id,
            attempt_id,
            committed_history_len,
            sampling_key,
            corrector_cache_prefix: context_cache_prefix(context),
            recent_history: recent_transcript_input(
                context,
                prompts.corrector.balance.history_window,
            ),
        }
    }
}

pub(crate) fn logical_authority(
    context: &CommittedContext,
    attempt_id: &str,
    request_id: &str,
    lane: &str,
    history: HistorySelection,
) -> Authority {
    authority_for_turn_ids(
        context,
        attempt_id,
        request_id,
        lane,
        history
            .select(&context.transcript)
            .iter()
            .map(|e| e.turn.id.clone())
            .collect(),
    )
}
pub(crate) fn authority_for_turn_ids(
    context: &CommittedContext,
    attempt_id: &str,
    request_id: &str,
    lane: &str,
    committed_turn_ids: Vec<String>,
) -> Authority {
    Authority {
        session_id: context.session.id.clone(),
        attempt_id: Some(attempt_id.into()),
        request_id: request_id.into(),
        lane: lane.into(),
        parent_turn_id: context.session.last_turn_id.clone(),
        context_revision: context.session.context_revision,
        committed_turn_ids,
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

impl HistorySelection {
    pub fn render(self, context: &crate::domain::turns::CommittedContext) -> String {
        match self {
            Self::Full => crate::components::review::inputs::render_transcript_prefix(
                context,
                context.transcript.len(),
            ),
            Self::Recent { turns } => {
                crate::components::review::inputs::recent_transcript_input(context, turns)
            }
        }
    }
}
