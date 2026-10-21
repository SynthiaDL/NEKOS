//! Writing owns prompts, history, output validation and native continuation.
mod draft;
pub mod expression;

pub use draft::{SuggestedOption, TurnDraft};

pub(crate) use draft::dialogue_text;
pub mod client;
pub mod config;
mod context;
pub mod inputs;
pub mod requests;
pub mod types;
mod writer_context;
use self::{
    context::{writer_context, writer_response},
    writer_context::WriterContext,
};
use crate::Result;
use crate::components::context::TurnContext;
use crate::components::error::Error as ComponentError;
use crate::components::writing::client::WriterClient;
use crate::components::writing::client::WriterOutput;
use crate::components::writing::config::WritingConfig;
use crate::inference::types::ModelContent;
use crate::storage::Storage;
/// Inputs owned by Writing, independent of review state and scheduling.
#[derive(Clone, Copy)]
pub(crate) struct WritingInput<'a> {
    pub(crate) turn: TurnContext<'a>,
    pub(crate) world_input: &'a str,
    pub(crate) sampling_key: &'a str,
}
/// Candidate and explicit repair instructions supplied by the workflow.
pub(crate) struct RevisionInput<'a> {
    pub(crate) candidate: &'a TurnDraft,
    pub(crate) repair: &'a str,
}
pub(crate) struct Writing<'a, W> {
    pub(crate) client: &'a W,
    pub(crate) prompt: &'a WritingConfig,
    pub(crate) storage: &'a Storage,
}
pub(crate) struct WritingSession {
    pub(crate) history: Vec<ModelContent>,
    pub(crate) history_model: String,
    pub(crate) history_backend: &'static str,
    pub(crate) draft_input: String,
    pub(crate) expression_draws: Option<Vec<crate::components::writing::expression::Draw>>,
}
pub(crate) struct Written {
    pub(crate) output: WriterOutput<TurnDraft>,
    pub(crate) response: ModelContent,
}
impl<W: WriterClient> Writing<'_, W> {
    pub(crate) async fn prepare(&self, input: &WritingInput<'_>) -> Result<WritingSession> {
        let scope = &input.turn;
        let history = WriterContext {
            storage: self.storage,
            writer: self.client,
        }
        .load_committed_history(scope.context, 0)
        .await?;
        let prepared = self::requests::writer_draft_input(
            scope.context,
            scope.input,
            input.world_input,
            self.prompt,
            input.sampling_key,
        )?;
        let text = prepared.text;
        let expression_draws = prepared.expression_draws;
        Ok(WritingSession {
            history_model: self.client.model_name().to_owned(),
            history_backend: self.client.backend_name(),
            history,
            draft_input: text,
            expression_draws,
        })
    }
    pub(crate) async fn draft(
        &self,
        scope: &TurnContext<'_>,
        session: &WritingSession,
    ) -> Result<WriterOutput<TurnDraft>> {
        self.client
            .write_context(
                &crate::components::prompt::render_player_character(
                    &self.prompt.instructions,
                    &scope.context.session.player_character,
                ),
                &writer_context(scope, &session.history, &session.draft_input),
                crate::components::writing::client::WriterOptions {
                    suggested_options_enabled: self.prompt.suggested_options_enabled,
                    thinking_enabled: self.prompt.thinking_enabled,
                },
            )
            .await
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
        mut output: WriterOutput<TurnDraft>,
    ) -> Result<Written> {
        output.value.validate(
            self.prompt.suggested_options_enabled,
            &scope.context.session.player_character,
        )?;
        let response = writer_response(&mut output, self.prompt.revision_thought_signatures)?;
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
        if session.history_model != self.client.model_name()
            || session.history_backend != self.client.backend_name()
        {
            transfer_history(&mut session.history)?;
            session.history_model = self.client.model_name().into();
            session.history_backend = self.client.backend_name();
        }
        if !self.prompt.revision_thought_signatures {
            for message in &mut session.history {
                message.clear_thought_signatures();
            }
        }
        let history = &mut session.history;
        let mut input = crate::components::writing::inputs::writer_revision_input(
            scope.context,
            scope.input,
            revision.candidate,
            revision.repair,
        );
        input.push_str(writing_input.world_input);
        self::requests::append_turn_reminder(&mut input, self.prompt);
        let output = self
            .client
            .write_context(
                &crate::components::prompt::render_player_character(
                    &self.prompt.instructions,
                    &scope.context.session.player_character,
                ),
                &writer_context(scope, history, &input),
                crate::components::writing::client::WriterOptions {
                    suggested_options_enabled: self.prompt.suggested_options_enabled,
                    thinking_enabled: self.prompt.thinking_enabled,
                },
            )
            .await?;
        self.accept(scope, history, &mut input, output)
    }
}

// Model-native metadata and hidden thought text cannot cross a Writer model boundary.
fn transfer_history(history: &mut [ModelContent]) -> Result<()> {
    for message in history {
        let text = message
            .parts
            .iter()
            .filter(|p| p["thought"] != true)
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
