//! Draft generation; classification requests are scheduled alongside audits afterwards.
use super::{
    AttemptTrace, NarrativeTurn, Result, ReviewWorldContext, TurnNarrativePipeline, WriterOutput,
    log_writer_completion,
};
use crate::components::writing::{TurnDraft, WritingSession};
use crate::inference::types::{ModelContent, StructuredClient};
pub(super) struct Drafted {
    pub(super) output: WriterOutput<TurnDraft>,
    pub(super) response: ModelContent,
    pub(super) session: WritingSession,
}
impl<W: StructuredClient, R: StructuredClient> TurnNarrativePipeline<'_, W, R> {
    pub(super) async fn generate_draft(
        &self,
        scope: &NarrativeTurn<'_>,
        world_context: &ReviewWorldContext,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Drafted> {
        let writing = self.writing();
        let mut session = writing
            .prepare(&scope.writing(&world_context.writer_world_input))
            .await?;
        let turn = scope.turn();
        (self.progress)(crate::orchestrator::TurnProgress::DraftGeneration);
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
