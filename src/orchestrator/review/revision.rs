//! Workflow owns the bounded revision policy, not the acceptance semantics.
use super::{
    AttemptTrace, Audited, Drafted, Result, ReviewFeedback, ReviewPipeline, ReviewTurn, Reviewed,
    RevisionCheck, RevisionDecision, RevisionState, log_writer_completion,
};
use crate::components::error::Error as ComponentError;
use crate::inference::types::StructuredClient;
impl<W: StructuredClient, C: StructuredClient, P> ReviewPipeline<'_, W, C, P> {
    pub(super) async fn revise_and_verify(
        &self,
        scope: &ReviewTurn<'_>,
        mut feedback: ReviewFeedback,
        mut draft: Drafted,
        mut audit: Audited,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Reviewed> {
        let max_revision_rounds = self.workflow.max_revision_rounds;
        let (final_result, response) = if let Some(requirements) = audit.report.repair.take() {
            if max_revision_rounds == 0 {
                return Err(ComponentError::InvalidModelOutput(
                    "draft requires repair but revision budget is zero".into(),
                )
                .into());
            }
            let mut state = RevisionState::new(requirements);
            let mut accepted = None;
            for round in 1..=max_revision_rounds {
                let written = self
                    .revision_writing()
                    .revise(
                        &scope.writing(&feedback.writer_world_input),
                        &super::RevisionInput {
                            candidate: state.candidate(&draft.output.value),
                            repair: &state.repair(),
                        },
                        &mut draft.session,
                    )
                    .await?;
                let diagnostic_name = if round == 1 {
                    "writer_revision".into()
                } else {
                    format!("writer_revision_{round}")
                };
                trace
                    .record_model_stage(
                        &diagnostic_name,
                        self.clients.revision.backend_name(),
                        self.clients.revision.model_name(),
                        &written.output,
                    )
                    .await?;
                log_writer_completion("revision", scope.attempt_id, Some(round), &written.output);
                let (verification, continuity) = self
                    .verify_revision(
                        scope,
                        &feedback,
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
                    written.output.value,
                    verification,
                    continuity,
                    &mut feedback,
                )? {
                    RevisionDecision::Accepted(value) => {
                        accepted = Some((value, written.response));
                        break;
                    }
                    RevisionDecision::Rejected {
                        source,
                        review,
                        candidate,
                    } => {
                        if round == max_revision_rounds {
                            return Err(ComponentError::InvalidModelOutput(format!(
                                "{source} failed after {max_revision_rounds} revision rounds: {review}"
                            )).into());
                        }
                        state.retry(candidate, review);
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
        let writer_model = draft.session.history_model;
        let balance_labels = audit.candidate_labels.for_draft(&final_result);
        let (plan, proposal_rejections) = feedback.into_parts();
        Ok(Reviewed {
            writer_model,
            draft: final_result,
            response,
            balance_labels,
            proposal_rejections,
            plan,
        })
    }
}
