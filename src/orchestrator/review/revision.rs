//! Bounded revision loop with explicit candidate and repair state.
use super::{
    AttemptTrace, Audited, CorrectorClient, Drafted, Error, MAX_REVISION_ROUNDS, ModelContent,
    Result, ReviewFeedback, ReviewPipeline, ReviewTurn, Reviewed, RevisionCheck, WriterClient,
    log_writer_completion, push_turn_reminder, rejection_requirements,
    verification_repair_instructions, writer_response, writer_revision_input,
};
#[derive(Clone)]
pub(super) struct RepairRequirements {
    pub(super) repair: String,
    pub(super) hard: String,
}
pub(super) struct RevisionState {
    original: RepairRequirements,
    pub(super) active: RepairRequirements,
    pub(super) candidate: crate::runtime_types::TurnDraft,
}
impl RevisionState {
    fn new(requirements: RepairRequirements, candidate: crate::runtime_types::TurnDraft) -> Self {
        Self {
            active: requirements.clone(),
            original: requirements,
            candidate,
        }
    }
    fn add_rejections(&mut self, records: &[crate::proposal_feedback::RejectionRecord]) {
        let requirements = rejection_requirements(records);
        self.original.repair.push_str(&requirements);
        self.original.hard.push_str(&requirements);
    }
    fn retry(&mut self, candidate: crate::runtime_types::TurnDraft, review: &str) {
        self.active = RepairRequirements {
            repair: verification_repair_instructions(&self.original.repair, review),
            hard: verification_repair_instructions(&self.original.hard, review),
        };
        self.candidate = candidate;
    }
}
impl<W: WriterClient, C: CorrectorClient> ReviewPipeline<'_, W, C> {
    pub(super) async fn revise_and_verify(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &mut ReviewFeedback<'_>,
        mut draft: Drafted,
        audit: Audited,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Reviewed> {
        let recognized_narrative = draft.output.value.narrative.clone();
        let (final_result, final_writer_response) = if let Some(requirements) = audit.repair {
            let mut state = RevisionState::new(requirements, draft.output.value.clone());
            let mut accepted = None;
            for round in 1..=MAX_REVISION_ROUNDS {
                let (revised, response) = self
                    .write_revision(scope, feedback, &state, &mut draft.history, round, trace)
                    .await?;
                let (verification, continuity) = self
                    .verify_revision(
                        scope,
                        feedback,
                        RevisionCheck {
                            original: &draft.output.value,
                            revised: &revised,
                            state: &state,
                            round,
                        },
                        trace,
                    )
                    .await?;
                let old_count = feedback.rejections.len();
                feedback.merge("verification", &verification.proposal_rejections)?;
                feedback.merge("revision_continuity", &continuity.proposal_rejections)?;
                feedback.refresh()?;
                state.add_rejections(&feedback.rejections[old_count..]);
                tracing::debug!(attempt_id = scope.attempt_id, revision_round = round, passed = verification.passed, review = %verification.review, "corrector verification result");
                if verification.passed && !continuity.requires_revision {
                    let mut revised = revised;
                    revised.elapsed_minutes = continuity.elapsed_minutes.ok_or_else(|| {
                        Error::InvalidModelOutput(
                            "revised continuity audit did not return elapsed_minutes".into(),
                        )
                    })?;
                    accepted = Some((revised, response));
                    break;
                }
                let (lane, review) = if verification.passed {
                    ("revised continuity audit", continuity.review)
                } else {
                    ("corrector verification", verification.review)
                };
                if round == MAX_REVISION_ROUNDS {
                    return Err(Error::InvalidModelOutput(format!(
                        "{lane} failed after {MAX_REVISION_ROUNDS} revision rounds: {review}"
                    )));
                }
                state.retry(revised, &review);
            }
            accepted.expect("a passing verification sets the accepted revision")
        } else {
            let mut value = draft.output.value;
            value.elapsed_minutes = audit.elapsed_minutes;
            (value, draft.response)
        };
        let balance_labels = (self.prompts.corrector.balance.is_some()
            && final_result.narrative == recognized_narrative)
            .then_some(audit.candidate_labels);
        Ok(Reviewed {
            draft: final_result,
            response: final_writer_response,
            balance_labels,
            proposal_rejections: feedback.new_rejections().to_vec(),
        })
    }
    pub(super) async fn write_revision(
        &self,
        scope: &ReviewTurn<'_>,
        feedback: &ReviewFeedback<'_>,
        state: &RevisionState,
        writer_history: &mut Vec<ModelContent>,
        round: usize,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<(crate::runtime_types::TurnDraft, ModelContent)> {
        let context = scope.context;
        let input = scope.input;
        let attempt_id = scope.attempt_id;
        let committed_boundary = scope.committed_boundary;
        let writer_instructions = &scope.writer_instructions;
        let mut revision_input = writer_revision_input(
            context,
            committed_boundary,
            input,
            &state.candidate,
            &state.active.repair,
            self.prompts.writer.options_enabled,
        );

        revision_input.push_str(&feedback.writer);
        push_turn_reminder(&mut revision_input, &self.prompts.writer);
        let revised = self
            .writer
            .write_context(
                writer_instructions,
                &scope.writer_context(writer_history, &revision_input),
                self.prompts.writer.options_enabled,
                self.prompts.writer.thinking_enabled,
            )
            .await?;
        let revised_response =
            writer_response(&revised, self.prompts.writer.revision_thought_signatures)?;
        writer_history.push(ModelContent::user_text(revision_input));
        writer_history.push(revised_response.clone());
        revised.value.validate(
            self.prompts.writer.options_enabled,
            &context.session.player_character,
        )?;
        let revision_stage = if round == 1 {
            "writer_revision".to_owned()
        } else {
            format!("writer_revision_{round}")
        };
        trace
            .record_model_stage(
                &revision_stage,
                self.writer.backend_name(),
                self.writer.model_name(),
                &revised,
            )
            .await?;

        log_writer_completion("revision", attempt_id, Some(round), &revised);

        Ok((revised.value, revised_response))
    }
}
