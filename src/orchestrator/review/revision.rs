//! Workflow owns the bounded revision policy, not the acceptance semantics.
use super::{
    AttemptTrace, Audited, CorrectorClient, Drafted, Error, MAX_REVISION_ROUNDS, Result,
    ReviewFeedback, ReviewPipeline, ReviewTurn, Reviewed, RevisionCheck, RevisionDecision,
    RevisionState, WriterClient, log_writer_completion,
};
impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    pub(super) async fn revise_and_verify(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &mut ReviewFeedback<'_>,
        mut draft: Drafted,
        mut audit: Audited,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Reviewed> {
        let (final_result, response) = if let Some(requirements) = audit.report.repair.take() {
            let mut state = RevisionState::new(requirements, draft.output.value.clone());
            let mut accepted = None;
            for round in 1..=MAX_REVISION_ROUNDS {
                let written = self
                    .writing()
                    .revise(scope, feedback, &state, &mut draft.session.history)
                    .await?;
                let diagnostic_name = if round == 1 {
                    "writer_revision".into()
                } else {
                    format!("writer_revision_{round}")
                };
                trace
                    .record_model_stage(
                        &diagnostic_name,
                        self.writer.backend_name(),
                        self.writer.model_name(),
                        &written.output,
                    )
                    .await?;
                log_writer_completion("revision", scope.attempt_id, Some(round), &written.output);
                let (verification, continuity) = self
                    .verify_revision(
                        scope,
                        feedback,
                        RevisionCheck {
                            original: &draft.output.value,
                            revised: &written.output.value,
                            state: &state,
                            round,
                        },
                        trace,
                    )
                    .await?;
                match state.assess(
                    written.output.value.clone(),
                    verification,
                    &continuity,
                    feedback,
                )? {
                    RevisionDecision::Accepted(value) => {
                        accepted = Some((value, written.response));
                        break;
                    }
                    RevisionDecision::Rejected { source, review } => {
                        if round == MAX_REVISION_ROUNDS {
                            return Err(Error::InvalidModelOutput(format!(
                                "{source} failed after {MAX_REVISION_ROUNDS} revision rounds: {review}"
                            )));
                        }
                        state.retry(written.output.value, review);
                    }
                }
            }
            accepted.expect("a passing verification sets the accepted revision")
        } else {
            (
                audit.report.accept_unrevised(draft.output.value),
                draft.response,
            )
        };
        let balance_labels = audit.candidate_labels.for_draft(&final_result);
        Ok(Reviewed {
            draft: final_result,
            response,
            balance_labels,
            proposal_rejections: feedback.new_rejections().to_vec(),
        })
    }
}
