//! Workflow owns the bounded revision policy, not the acceptance semantics.
use super::{
    AttemptTrace, Audited, Drafted, NarrativeTurn, Result, ReviewWorldContext, RevisionCheck,
    RevisionDecision, RevisionState, TurnNarrative, TurnNarrativePipeline, log_writer_completion,
};
use crate::components::error::Error as ComponentError;
use crate::inference::types::StructuredClient;
impl<W: StructuredClient, R: StructuredClient> TurnNarrativePipeline<'_, W, R> {
    pub(super) async fn revise_and_verify(
        &self,
        scope: &NarrativeTurn<'_>,
        mut world_context: ReviewWorldContext,
        mut draft: Drafted,
        mut audit: Audited,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<TurnNarrative> {
        let max_revision_rounds = self.workflow.max_revision_rounds;
        let (final_result, response) = if let Some(requirements) = audit.report.repair.take() {
            let mut state = RevisionState::new(requirements);
            let mut accepted = None;
            for round in 1..=max_revision_rounds {
                (self.progress)(crate::orchestrator::TurnProgress::Revision {
                    round,
                    max_rounds: max_revision_rounds,
                });
                let written = self
                    .revision_writing()
                    .revise(
                        &scope.writing(&world_context.writer_world_input),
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
                        self.revision_client.backend_name(),
                        self.revision_client.model_name(),
                        &written.output,
                    )
                    .await?;
                log_writer_completion("revision", scope.attempt_id, Some(round), &written.output);
                let (verification, continuity) = self
                    .verify_revision(
                        scope,
                        &world_context,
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
                    &mut world_context,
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
        let expression_labels = audit
            .candidate_labels
            .into_iter()
            .filter(|c| c.matches(&final_result.narrative))
            .collect();
        let (plan, proposal_rejections) = world_context.into_parts();
        Ok(TurnNarrative {
            writer_model,
            draft: final_result,
            response,
            expression_labels,
            proposal_rejections,
            plan,
        })
    }
}
