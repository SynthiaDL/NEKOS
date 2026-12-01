//! Writing owns prompts, history, output validation and native continuation.
mod draft;
pub mod persistence;

pub use draft::{CheckedTurnDraft, DraftChecked, TurnDraft, TurnDraftData};

pub mod client;
pub mod config;
pub mod inputs;
pub(crate) mod native_history;
pub mod requests;
pub mod types;
use crate::Result;
use crate::components::context::{
    HistorySelection, TurnContext, context_cache_prefix, logical_authority,
};
use crate::components::error::Error as ComponentError;
use crate::components::writing::client::WriterOutput;
use crate::components::writing::config::CheckedWritingConfig;
use nekos_inference::{
    ContextKind, LogicalContext,
    types::{ModelContent, StructuredClient},
};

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
    pub(crate) history: Vec<ModelContent>,
    pub(crate) history_model: String,
    pub(crate) history_backend: &'static str,
    pub(crate) draft_input: String,
    pub(crate) last_world_input: String,
}
pub(crate) struct Written {
    pub(crate) output: WriterOutput<CheckedTurnDraft>,
    pub(crate) response: ModelContent,
}
impl<W: StructuredClient> Writing<'_, W> {
    pub(crate) fn prepare(&self, input: &WritingInput<'_>) -> WritingSession {
        let scope = &input.turn;
        let history = self.history.to_vec();
        let text = self::requests::writer_draft_input(
            scope.context,
            scope.input,
            input.world_input,
            input.timing,
            self.config,
        );
        WritingSession {
            history_model: self.client.model_name().to_owned(),
            history_backend: self.client.backend_name(),
            history,
            draft_input: text,
            last_world_input: input.world_input.to_owned(),
        }
    }
    pub(crate) async fn draft(
        &self,
        scope: &TurnContext<'_>,
        session: &WritingSession,
    ) -> Result<WriterOutput<TurnDraft>> {
        client::write_context(
            self.client,
            &crate::components::prompt::render_player_character(
                &self.config.instructions,
                &scope.context.session.player_character,
            ),
            &writer_logical_context(scope, &session.history, &session.draft_input),
            crate::components::writing::client::WriterOptions {
                thinking_enabled: self.config.thinking_enabled,
            },
        )
        .await
    }
    /// Build a `(StructuredRequest, LogicalContext)` pair for background `writer_draft` prewarm,
    /// sharing the exact committed history, instructions, schema and options used by `draft()`.
    pub(crate) fn prewarm_draft_request(
        &self,
        scope: &TurnContext<'_>,
    ) -> Result<(nekos_inference::types::StructuredRequest, LogicalContext)> {
        let context = writer_logical_context(scope, self.history, "");
        let instructions = crate::components::prompt::render_player_character(
            &self.config.instructions,
            &scope.context.session.player_character,
        );
        let request = client::writer_request(
            self.client,
            &instructions,
            &context,
            crate::components::writing::client::WriterOptions {
                thinking_enabled: self.config.thinking_enabled,
            },
        )?;
        Ok((request, context))
    }
    pub(crate) fn accept_draft(
        &self,
        scope: &TurnContext<'_>,
        session: &mut WritingSession,
        output: WriterOutput<TurnDraft>,
    ) -> Result<Written> {
        self.accept(
            scope,
            &mut session.history,
            &mut session.draft_input,
            output,
        )
    }
    fn accept(
        &self,
        scope: &TurnContext<'_>,
        history: &mut Vec<ModelContent>,
        input: &mut String,
        output: WriterOutput<TurnDraft>,
    ) -> Result<Written> {
        let output = WriterOutput {
            value: output
                .value
                .check(&scope.context.session.player_character)?,
            usage: output.usage,
            metrics: output.metrics,
            input: output.input,
            context: output.context,
        };
        let (output, response) =
            extract_native_response(output, self.config.retain_attempt_thought_signatures)?;
        history.push(ModelContent::user_text(std::mem::take(input)));
        history.push(response.clone());
        Ok(Written { output, response })
    }
    pub(crate) async fn revise(
        &self,
        writing_input: &WritingInput<'_>,
        revision: &RevisionInput<'_>,
        session: &mut WritingSession,
    ) -> Result<Written> {
        let scope = &writing_input.turn;
        let same_session = session.history_model == self.client.model_name()
            && session.history_backend == self.client.backend_name();
        if !same_session {
            transfer_history(&mut session.history)?;
            session.history_model = self.client.model_name().into();
            session.history_backend = self.client.backend_name();
        }
        if !self.config.retain_attempt_thought_signatures {
            for message in &mut session.history {
                message.clear_thought_signatures();
            }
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
            )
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
            )
        };
        let history = &mut session.history;
        let output = client::write_context(
            self.client,
            &crate::components::prompt::render_player_character(
                &self.config.instructions,
                &scope.context.session.player_character,
            ),
            &writer_logical_context(scope, history, &input),
            crate::components::writing::client::WriterOptions {
                thinking_enabled: self.config.thinking_enabled,
            },
        )
        .await?;
        self.accept(scope, history, &mut input, output)
    }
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
    preserve_revision_thought_signature: bool,
) -> Result<(WriterOutput<T>, ModelContent)> {
    let response = match output.context.take() {
        Some(response) => response,
        None => ModelContent::model_text(serde_json::to_string(&output.value)?),
    };
    let response = if preserve_revision_thought_signature {
        response
    } else {
        response.without_thought_signatures()
    };
    Ok((output, response))
}

fn writer_logical_context(
    scope: &TurnContext<'_>,
    history: &[ModelContent],
    input: &str,
) -> LogicalContext {
    LogicalContext {
        input_binding: nekos_inference::InputBinding::Whole,
        authority: Some(logical_authority(
            scope.context,
            scope.attempt_id,
            scope.request_id,
            "writer",
            HistorySelection::Full,
        )),
        kind: ContextKind::History,
        base_scope: None,
        fixed: vec![ModelContent::user_text(context_cache_prefix(scope.context))],
        history: history.to_vec(),
        input: input.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use nekos_contracts::Usage;
    use nekos_inference::types::ModelMetrics;
    #[test]
    fn model_handoff_keeps_visible_text_only_and_rejects_opaque_history() {
        let mut history = vec![ModelContent {
            role: "model".into(),
            parts: vec![
                serde_json::json!({"thought":true,"text":"private","thoughtSignature":"signed"}),
                serde_json::json!({"text":"visible","thoughtSignature":"signed","provider_metadata":{}}),
                serde_json::json!({"text":"next"}),
            ],
        }];
        transfer_history(&mut history).unwrap();
        assert_eq!(history, vec![ModelContent::model_text("visible\nnext")]);
        let mut opaque = vec![ModelContent {
            role: "model".into(),
            parts: vec![serde_json::json!({"thought":true,"text":"private"})],
        }];
        assert!(transfer_history(&mut opaque).is_err());
    }
    #[test]
    fn same_attempt_native_parts_follow_explicit_signature_policy() {
        let mut native = ModelContent::model_text("visible");
        native.parts.insert(
            0,
            serde_json::json!({"thought": true, "text": "reason", "thoughtSignature": "signed"}),
        );
        let output = WriterOutput {
            value: serde_json::json!({"narrative":"visible"}),
            usage: Usage::ZERO,
            metrics: ModelMetrics::default(),
            input: None,
            context: Some(native.clone()),
        };
        let (consumed, preserved) = extract_native_response(output, true).unwrap();
        assert_eq!(preserved, native);
        assert!(consumed.context.is_none());
        let replay = WriterOutput {
            context: Some(native.clone()),
            ..consumed
        };
        let (_, stripped) = extract_native_response(replay, false).unwrap();
        assert_eq!(stripped, native.without_thought_signatures());
    }
}
