//! Draft generation; classification requests are scheduled alongside audits afterwards.
use super::{
    AttemptTrace, NarrativeTurn, Result, ReviewFeedback, TurnNarrativePipeline, WriterOutput,
    log_writer_completion,
};
use crate::components::writing::{TurnDraft, WritingSession};
use crate::inference::types::{ModelContent, StructuredClient};
pub(super) struct Drafted {
    pub(super) output: WriterOutput<TurnDraft>,
    pub(super) response: ModelContent,
    pub(super) session: WritingSession,
}
impl<W: StructuredClient, C: StructuredClient> TurnNarrativePipeline<'_, W, C> {
    pub(super) async fn generate_draft(
        &self,
        scope: &NarrativeTurn<'_>,
        feedback: &ReviewFeedback,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Drafted> {
        let writing = self.writing();
        let mut session = writing
            .prepare(&scope.writing(&feedback.writer_world_input))
            .await?;
        let turn = scope.turn();
        let output = writing.draft(&turn, &session).await?;
        trace
            .record_model_stage(
                "writer_draft",
                self.draft_client.backend_name(),
                self.draft_client.model_name(),
                &output,
            )
            .await?;
        let written = writing.accept_draft(&turn, &mut session, output)?;
        log_writer_completion("draft", scope.attempt_id, None, &written.output);
        Ok(Drafted {
            output: written.output,
            response: written.response,
            session,
        })
    }
}
