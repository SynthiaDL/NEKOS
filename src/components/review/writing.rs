//! Writing owns prompts, history, output validation and native continuation.
use super::{
    context::{ReviewTurn, writer_response},
    feedback::ReviewFeedback,
    requirements::RevisionState,
    writer_context::WriterContext,
};
use crate::{
    Result,
    components::review::client::{WriterClient, WriterOutput},
    domain::narrative::TurnDraft,
    inference::types::ModelContent,
    prompt_config::WriterPrompt,
    storage::Storage,
};
pub(crate) struct Writing<'a, W> {
    pub(crate) client: &'a W,
    pub(crate) prompt: &'a WriterPrompt,
    pub(crate) storage: &'a Storage,
}
pub(crate) struct WritingSession {
    pub(crate) history: Vec<ModelContent>,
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
        .writer_history(scope.context, 0)
        .await?;
        let prepared = super::requests::writer_draft_input(
            scope.context,
            scope.input,
            &feedback.writer,
            self.prompt,
            &scope.boundary,
        )?;
        let text = prepared.text;
        let expression_draws = prepared.expression_draws;
        Ok(WritingSession {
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
                &scope.writer_instructions,
                &scope.writer_context(&session.history, &session.draft_input),
                self.prompt.options_enabled,
                self.prompt.thinking_enabled,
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
            self.prompt.options_enabled,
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
        history: &mut Vec<ModelContent>,
    ) -> Result<Written> {
        let mut input = crate::components::review::inputs::writer_revision_input(
            scope.context,
            scope.committed_boundary,
            scope.input,
            &state.candidate,
            &state.repair(),
            self.prompt.options_enabled,
        );
        input.push_str(&feedback.writer);
        super::requests::append_turn_reminder(&mut input, self.prompt);
        let output = self
            .client
            .write_context(
                &scope.writer_instructions,
                &scope.writer_context(history, &input),
                self.prompt.options_enabled,
                self.prompt.thinking_enabled,
            )
            .await?;
        self.accept(scope, history, input, output)
    }
}
