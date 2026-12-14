//! Writing owns prompts, history, output validation and native continuation.
mod draft;
pub mod persistence;

pub use draft::{CheckedTurnDraft, DraftChecked, TurnDraft, TurnDraftData};

pub mod client;
pub mod config;
pub mod inputs;
pub(crate) mod native_history;
pub mod requests;
use crate::Result;
use crate::components::context::{
    HistoryEntry, PrefixScope, StoryContext, TurnContext, context_cache_prefix,
    full_logical_authority,
};
use crate::components::error::Error as ComponentError;
use crate::components::writing::client::WriterOutput;
use crate::components::writing::config::CheckedWritingConfig;
use nekos_inference::{
    ContextKind, HistoryLaneOutcome, LogicalContext,
    types::{ModelContent, ModelOutput, StructuredClient},
};

pub(crate) const WRITER_LANE: &str = "writer";

/// Build Writing's history-lane completion outcome for a committed turn.
pub(crate) fn history_lane_outcome(
    committed_messages: Option<&[ModelContent]>,
) -> HistoryLaneOutcome<'_> {
    match committed_messages {
        Some(committed_messages) => HistoryLaneOutcome::Reconcile {
            lane: WRITER_LANE,
            committed_messages,
        },
        None => HistoryLaneOutcome::Invalidate { lane: WRITER_LANE },
    }
}

/// Inputs owned by Writing, independent of review state and scheduling.
#[derive(Clone, Copy)]
pub(crate) struct WritingInput<'a> {
    pub(crate) turn: TurnContext<'a>,
    pub(crate) world_input: &'a str,
    pub(crate) timing: Option<self::inputs::TurnTiming<'a>>,
}
/// Candidate and explicit repair instructions supplied by the workflow.
pub(crate) struct RevisionInput<'a> {
    pub(crate) candidate: &'a CheckedTurnDraft,
    pub(crate) repair: &'a str,
}
pub(crate) struct Writing<'a, W> {
    pub(crate) client: &'a W,
    pub(crate) config: &'a CheckedWritingConfig,
    pub(crate) history: &'a [ModelContent],
}
pub(crate) struct WritingSession {
    history: Vec<ModelContent>,
    committed_len: usize,
    history_model: String,
    history_backend: &'static str,
    draft_input: String,
    last_world_input: String,
}
impl WritingSession {
    /// Pre-turn committed prefix (fixed context cache prefix + committed history prior to
    /// the current turn's draft) used to reconcile the physical writer lane on an unrevised commit.
    pub(crate) fn unrevised_committed_prefix(&self, context: &StoryContext) -> Vec<ModelContent> {
        let mut prefix = Vec::with_capacity(self.committed_len + 1);
        prefix.push(ModelContent::user_text(context_cache_prefix(context)));
        prefix.extend_from_slice(&self.history[..self.committed_len]);
        prefix
    }

    pub(crate) fn into_history_model(self) -> String {
        self.history_model
    }
}
pub(crate) struct Written {
    pub(crate) output: WriterOutput<CheckedTurnDraft>,
    pub(crate) response: ModelContent,
}
impl<W: StructuredClient> Writing<'_, W> {
    pub(crate) fn prepare(&self, input: &WritingInput<'_>) -> Result<WritingSession> {
        let scope = &input.turn;
        let history = self.history.to_vec();
        let committed_len = history.len();
        let text = self::requests::writer_draft_input(
            scope.context,
            scope.input,
            input.world_input,
            input.timing,
            self.config,
        )?;
        Ok(WritingSession {
            history_model: self.client.model_name().to_owned(),
            history_backend: self.client.backend_name(),
            history,
            committed_len,
            draft_input: text,
            last_world_input: input.world_input.to_owned(),
        })
    }
    pub(crate) async fn draft<F, Fut>(
        &self,
        scope: &TurnContext<'_>,
        session: &mut WritingSession,
        record_stage: F,
    ) -> Result<Written>
    where
        F: FnOnce(ModelOutput<serde_json::Value>) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        let output = client::write_checked(
            self.client,
            &crate::components::prompt::render_player_character(
                &self.config.instructions,
                &scope.context.session.player_character,
            ),
            &writer_logical_context(scope, self.config, &session.history, &session.draft_input),
            &scope.context.session.player_character,
            record_stage,
        )
        .await?;
        accept_written(&mut session.history, &mut session.draft_input, output)
    }
    /// Build a `(StructuredRequest, LogicalContext)` pair for background `writer_draft` prewarm,
    /// sharing the exact committed history, instructions, schema and options used by `draft()`.
    pub(crate) fn prewarm_draft_request(
        &self,
        scope: &TurnContext<'_>,
    ) -> Result<(nekos_inference::types::StructuredRequest, LogicalContext)> {
        let context = writer_logical_context(scope, self.config, self.history, "");
        let instructions = crate::components::prompt::render_player_character(
            &self.config.instructions,
            &scope.context.session.player_character,
        );
        let request = client::writer_request(&instructions, &context)?;
        Ok((request, context))
    }
    pub(crate) async fn revise<F, Fut>(
        &self,
        writing_input: &WritingInput<'_>,
        revision: &RevisionInput<'_>,
        session: &mut WritingSession,
        record_stage: F,
    ) -> Result<Written>
    where
        F: FnOnce(ModelOutput<serde_json::Value>) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        let scope = &writing_input.turn;
        let same_session = session.history_model == self.client.model_name()
            && session.history_backend == self.client.backend_name();
        if !same_session {
            transfer_history(&mut session.history)?;
            session.history_model = self.client.model_name().into();
            session.history_backend = self.client.backend_name();
        }
        let mut input = if same_session {
            let updated_world = (writing_input.world_input != session.last_world_input)
                .then_some(writing_input.world_input);
            if updated_world.is_some() {
                session.last_world_input = writing_input.world_input.to_owned();
            }
            self::requests::writer_revision_continuation_input(
                revision.repair,
                updated_world,
                self.config,
            )?
        } else {
            session.last_world_input = writing_input.world_input.to_owned();
            self::requests::writer_revision_turn_input(
                scope.context,
                scope.input,
                revision.candidate,
                revision.repair,
                writing_input.world_input,
                writing_input.timing,
                self.config,
            )?
        };
        let history = &mut session.history;
        let output = client::write_checked(
            self.client,
            &crate::components::prompt::render_player_character(
                &self.config.instructions,
                &scope.context.session.player_character,
            ),
            &writer_logical_context(scope, self.config, history, &input),
            &scope.context.session.player_character,
            record_stage,
        )
        .await?;
        accept_written(history, &mut input, output)
    }
}

fn accept_written(
    history: &mut Vec<ModelContent>,
    input: &mut String,
    output: WriterOutput<CheckedTurnDraft>,
) -> Result<Written> {
    let (output, response) = extract_native_response(output)?;
    history.push(ModelContent::user_text(std::mem::take(input)));
    history.push(response.clone());
    Ok(Written { output, response })
}

// Model-native metadata and hidden thought text cannot cross a Writer model boundary.
fn transfer_history(history: &mut [ModelContent]) -> Result<()> {
    for message in history {
        let text = message.visible_text();
        if text.is_empty() {
            return Err(ComponentError::InvalidModelOutput(
                "cannot transfer a native message without visible text to a different Writer model"
                    .into(),
            )
            .into());
        }
        *message = ModelContent::text(&message.role, text);
    }
    Ok(())
}

fn extract_native_response<T: serde::Serialize>(
    mut output: WriterOutput<T>,
) -> Result<(WriterOutput<T>, ModelContent)> {
    let response = match output.context.take() {
        Some(response) => response,
        None => ModelContent::model_text(serde_json::to_string(&output.value)?),
    };
    Ok((output, response))
}

fn writer_history_entries(
    scope: &TurnContext<'_>,
    history: &[ModelContent],
) -> Vec<HistoryEntry> {
    let committed_len = scope.context.transcript.len();
    history
        .chunks(2)
        .enumerate()
        .map(|(pair_idx, pair)| {
            let id = if let Some(turn) = scope.context.transcript.get(pair_idx) {
                turn.turn.id.clone()
            } else {
                format!("revision:{}:{}", scope.attempt_id, pair_idx - committed_len)
            };
            HistoryEntry::new(id, pair.to_vec())
        })
        .collect()
}

fn writer_logical_context(
    scope: &TurnContext<'_>,
    config: &CheckedWritingConfig,
    history: &[ModelContent],
    input: &str,
) -> LogicalContext {
    LogicalContext {
        input_binding: nekos_inference::InputBinding::Whole,
        authority: Some(full_logical_authority(
            scope.context,
            scope.attempt_id,
            scope.request_id,
            WRITER_LANE,
        )),
        kind: ContextKind::History,
        prefix_scope: PrefixScope::Private,
        compaction: config.history.compaction_policy(),
        required_from_entry_id: None,
        fixed: vec![ModelContent::user_text(context_cache_prefix(scope.context))],
        history: writer_history_entries(scope, history),
        input: input.into(),
    }
}

#[cfg(test)]
mod tests;
