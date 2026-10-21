//! Writing owns prompts, history, output validation and native continuation.
use super::{
    context::{ReviewTurn, writer_response},
    feedback::ReviewFeedback,
    requirements::RevisionState,
    writer_context::WriterContext,
};
use crate::domain::Error as DomainError;
use crate::{
    Result,
    components::review::client::{WriterClient, WriterOutput},
    components::review::config::WritingConfig,
    domain::narrative::TurnDraft,
    inference::types::ModelContent,
    storage::Storage,
};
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
    pub(crate) expression_draws: Option<Vec<crate::domain::expression::Draw>>,
}
pub(crate) struct Written {
    pub(crate) output: WriterOutput<TurnDraft>,
    pub(crate) response: ModelContent,
}
impl<W: WriterClient> Writing<'_, W> {
    pub(crate) async fn prepare(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
    ) -> Result<WritingSession> {
        let history = WriterContext {
            storage: self.storage,
            writer: self.client,
        }
        .load_committed_history(scope.context, 0)
        .await?;
        let prepared = super::requests::writer_draft_input(
            scope.context,
            scope.input,
            &feedback.writer_world_input,
            self.prompt,
            &scope.sampling_key,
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
        scope: &ReviewTurn<'_>,
        session: &WritingSession,
    ) -> Result<WriterOutput<TurnDraft>> {
        self.client
            .write_context(
                &crate::components::prompt::render_player_character(
                    &self.prompt.instructions,
                    &scope.context.session.player_character,
                ),
                &scope.writer_context(&session.history, &session.draft_input),
                crate::components::review::client::WriterOptions {
                    suggested_options_enabled: self.prompt.suggested_options_enabled,
                    thinking_enabled: self.prompt.thinking_enabled,
                },
            )
            .await
    }
    pub(crate) fn accept_draft(
        &self,
        scope: &ReviewTurn<'_>,
        session: &mut WritingSession,
        output: WriterOutput<TurnDraft>,
    ) -> Result<Written> {
        self.accept(
            scope,
            &mut session.history,
            session.draft_input.clone(),
            output,
        )
    }
    fn accept(
        &self,
        scope: &ReviewTurn<'_>,
        history: &mut Vec<ModelContent>,
        input: String,
        output: WriterOutput<TurnDraft>,
    ) -> Result<Written> {
        output.value.validate(
            self.prompt.suggested_options_enabled,
            &scope.context.session.player_character,
        )?;
        let response = writer_response(&output, self.prompt.revision_thought_signatures)?;
        history.push(ModelContent::user_text(input));
        history.push(response.clone());
        Ok(Written { output, response })
    }
    pub(crate) async fn revise(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        state: &RevisionState,
        session: &mut WritingSession,
    ) -> Result<Written> {
        if session.history_model != self.client.model_name()
            || session.history_backend != self.client.backend_name()
        {
            for message in &mut session.history {
                let text = message
                    .parts
                    .iter()
                    .filter(|p| p["thought"] != true)
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.is_empty() {
                    return Err(DomainError::InvalidModelOutput("cannot transfer a native message without visible text to a different Writer model".into()).into());
                }
                *message = ModelContent::text(&message.role, text);
            }
            session.history_model = self.client.model_name().into();
            session.history_backend = self.client.backend_name();
        }
        if !self.prompt.revision_thought_signatures {
            for message in &mut session.history {
                *message = message.clone().without_thought_signatures();
            }
        }
        let history = &mut session.history;
        let mut input = crate::components::review::inputs::writer_revision_input(
            scope.context,
            scope.input,
            &state.candidate,
            &state.repair(),
        );
        input.push_str(&feedback.writer_world_input);
        super::requests::append_turn_reminder(&mut input, self.prompt);
        let output = self
            .client
            .write_context(
                &crate::components::prompt::render_player_character(
                    &self.prompt.instructions,
                    &scope.context.session.player_character,
                ),
                &scope.writer_context(history, &input),
                crate::components::review::client::WriterOptions {
                    suggested_options_enabled: self.prompt.suggested_options_enabled,
                    thinking_enabled: self.prompt.thinking_enabled,
                },
            )
            .await?;
        self.accept(scope, history, input, output)
    }
}
